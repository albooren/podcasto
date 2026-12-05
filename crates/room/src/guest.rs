//! A guest's connection to the host's room, with automatic reconnection.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use quinn::{Connection, VarInt};
use serde::Serialize;
use tokio::sync::Notify;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use crate::clock::{Offset, OffsetEstimator};
use crate::guest_upload::{self, UploadHost, Uploads};
use crate::invite::Invite;
use crate::proto::{self, ControlMsg, MAX_AUDIO_PAYLOAD, ParticipantInfo};
use crate::tls::{SERVER_NAME, pinned_client_config};
use crate::{now_ns, push_audio, runtime};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const BACKOFF: [Duration; 5] = [
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(10),
];
const FINGERPRINT_MISMATCH: &str = "Host'un sertifikası davetteki parmak iziyle eşleşmiyor. Bağlantı güvenli değil; host'tan yeni bir davet isteyin.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GuestEvent {
    Connected {
        participant_id: u32,
    },
    Waiting,
    Admitted,
    /// The host turned the invitation down, or it is invalid. Final.
    Rejected {
        reason: String,
    },
    /// The host took this guest out of the room. Final.
    Removed,
    /// The host muted this guest's live audio.
    Muted,
    Participants {
        list: Vec<ParticipantInfo>,
    },
    StartRecording {
        session_id: String,
        title: String,
        host_start_ns: u64,
        video_max: Option<String>,
    },
    StopRecording {
        session_id: String,
    },
    Marker {
        label: String,
    },
    /// Lost the host; reconnecting in the background.
    Disconnected {
        reason: String,
    },
    /// Upload of a take to the host: audio data bytes the host confirmed out of those on
    /// disk, the same for video; `audio_done` once the audio and `session.json` are
    /// verified there, `done` once everything (including promised video) is.
    TransferProgress {
        session_id: String,
        acked_bytes: u64,
        total_bytes: u64,
        video_acked_bytes: u64,
        video_total_bytes: u64,
        audio_done: bool,
        done: bool,
        failure: Option<String>,
    },
}

/// The guest's local recording state, sent to the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusReport {
    pub session_id: String,
    pub elapsed_frames: u64,
    pub dropped_frames: u64,
    pub failure: Option<String>,
    pub state: String,
    pub video: Option<String>,
}

#[derive(Default)]
struct State {
    participant_id: Option<u32>,
    /// The host's secret for coming back as `participant_id`.
    resume: Option<String>,
    conn: Option<Connection>,
    tx: Option<UnboundedSender<ControlMsg>>,
    events: Vec<GuestEvent>,
    audio: VecDeque<(u32, u32, Vec<u8>)>,
    clock: OffsetEstimator,
    muted: bool,
}

struct Shared {
    invite: Invite,
    name: String,
    ended: AtomicBool,
    reconnect: Notify,
    state: Mutex<State>,
    uploads: Mutex<Uploads>,
}

impl UploadHost for Shared {
    fn uploads(&self) -> MutexGuard<'_, Uploads> {
        self.uploads.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn emit(&self, e: GuestEvent) {
        self.event(e);
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn event(&self, e: GuestEvent) {
        self.lock().events.push(e);
    }

    fn end(&self) {
        self.ended.store(true, Ordering::SeqCst);
        self.reconnect.notify_waiters();
    }
}

pub struct RoomGuest {
    rt: Option<tokio::runtime::Runtime>,
    shared: Arc<Shared>,
}

enum Outcome {
    /// Rejected, removed or left: do not reconnect.
    Ended,
    /// Network trouble: try again.
    Lost { reason: String, was_connected: bool },
}

impl RoomGuest {
    /// Starts connecting in the background and returns at once; watch `poll_events`.
    pub fn connect(invite: Invite, name: String) -> RoomGuest {
        let shared = Arc::new(Shared {
            invite,
            name,
            ended: AtomicBool::new(false),
            reconnect: Notify::new(),
            state: Mutex::new(State::default()),
            uploads: Mutex::new(Uploads::default()),
        });
        let rt = match runtime() {
            Ok(rt) => rt,
            Err(e) => {
                shared.event(GuestEvent::Disconnected {
                    reason: e.to_string(),
                });
                return RoomGuest { rt: None, shared };
            }
        };
        let s = Arc::clone(&shared);
        rt.spawn(async move { run(s).await });
        RoomGuest {
            rt: Some(rt),
            shared,
        }
    }

    pub fn participant_id(&self) -> Option<u32> {
        self.shared.lock().participant_id
    }

    pub fn poll_events(&self) -> Vec<GuestEvent> {
        std::mem::take(&mut self.shared.lock().events)
    }

    /// Sends one Opus packet; dropped while muted or offline (live audio is never queued).
    pub fn send_audio(&self, seq: u32, payload: &[u8]) {
        if payload.len() > MAX_AUDIO_PAYLOAD {
            return;
        }
        let st = self.shared.lock();
        if st.muted {
            return;
        }
        if let Some(conn) = &st.conn {
            let _ = conn.send_datagram(proto::encode_datagram(0, seq, payload));
        }
    }

    /// Next packet from the room: `(sender_id, seq, opus)`; sender 0 is the host.
    pub fn recv_audio(&self) -> Option<(u32, u32, Vec<u8>)> {
        self.shared.lock().audio.pop_front()
    }

    pub fn is_muted(&self) -> bool {
        self.shared.lock().muted
    }

    pub fn set_muted(&self, muted: bool) {
        let mut st = self.shared.lock();
        st.muted = muted;
        if let Some(tx) = &st.tx {
            let _ = tx.send(ControlMsg::SetMuted { muted });
        }
    }

    /// Starts sending a take's folder to the host (growing files included).
    pub fn upload(&self, session_id: &str, dir: std::path::PathBuf) {
        self.shared.uploads().add(session_id, dir, Instant::now());
    }

    /// The take has ended: its files are final and `session.json` may be sent.
    pub fn finish_upload(&self, session_id: &str) {
        self.shared.uploads().finish(session_id);
    }

    /// A take still has to reach the host.
    pub fn transfers_pending(&self) -> bool {
        self.shared.uploads().pending()
    }

    pub fn report_status(&self, s: StatusReport) {
        if let Some(tx) = &self.shared.lock().tx {
            let _ = tx.send(ControlMsg::RecordingStatus {
                session_id: s.session_id,
                elapsed_frames: s.elapsed_frames,
                dropped_frames: s.dropped_frames,
                failure: s.failure,
                state: s.state,
                video: s.video,
            });
        }
    }

    /// `host clock = guest clock + offset`, best estimate so far.
    pub fn clock_offset(&self) -> Option<Offset> {
        self.shared.lock().clock.estimate()
    }

    /// Closes the current connection and reconnects (e.g. after a network change).
    pub fn drop_connection(&self) {
        if let Some(conn) = &self.shared.lock().conn {
            conn.close(VarInt::from_u32(0), b"reconnecting");
        }
    }

    pub fn leave(&self) {
        self.shared.end();
        if let Some(conn) = self.shared.lock().conn.take() {
            conn.close(VarInt::from_u32(0), b"left");
        }
    }
}

impl Drop for RoomGuest {
    fn drop(&mut self) {
        self.leave();
        if let Some(rt) = self.rt.take() {
            rt.shutdown_background();
        }
    }
}

async fn run(shared: Arc<Shared>) {
    let mut attempt = 0usize;
    // Repeated failures are reported once; a new reason (e.g. a certificate change) again.
    let mut last_reported: Option<String> = None;
    while !shared.ended.load(Ordering::SeqCst) {
        match session(&shared).await {
            Outcome::Ended => break,
            Outcome::Lost {
                reason,
                was_connected,
            } => {
                if shared.ended.load(Ordering::SeqCst) {
                    break;
                }
                if was_connected {
                    attempt = 0;
                }
                if was_connected || last_reported.as_deref() != Some(reason.as_str()) {
                    last_reported = Some(reason.clone());
                    shared.event(GuestEvent::Disconnected { reason });
                }
                let wait = BACKOFF[attempt.min(BACKOFF.len() - 1)];
                attempt += 1;
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    _ = shared.reconnect.notified() => {}
                }
            }
        }
    }
    shared.lock().conn = None;
}

async fn dial(shared: &Shared) -> Result<Connection, Outcome> {
    let (cfg, mismatch) =
        pinned_client_config(shared.invite.fingerprint).map_err(|e| Outcome::Lost {
            reason: e.to_string(),
            was_connected: false,
        })?;
    let mut last = "Host'a ulaşılamadı.".to_string();
    let mut saw_mismatch = false;
    for addr in &shared.invite.addrs {
        let Ok(resolved) = tokio::net::lookup_host(addr.as_str()).await else {
            last = format!("{addr} çözümlenemedi.");
            continue;
        };
        for sa in resolved {
            let bind: SocketAddr = if sa.is_ipv4() {
                ([0, 0, 0, 0], 0).into()
            } else {
                ([0u16; 8], 0).into()
            };
            let Ok(endpoint) = quinn::Endpoint::client(bind) else {
                continue;
            };
            mismatch.store(false, Ordering::SeqCst);
            let Ok(connecting) = endpoint.connect_with(cfg.clone(), sa, SERVER_NAME) else {
                continue;
            };
            match tokio::time::timeout(CONNECT_TIMEOUT, connecting).await {
                Ok(Ok(conn)) => return Ok(conn),
                Ok(Err(e)) => last = format!("{addr}: {e}"),
                Err(_) => last = format!("{addr}: zaman aşımı"),
            }
            if mismatch.load(Ordering::SeqCst) {
                saw_mismatch = true;
                last = FINGERPRINT_MISMATCH.into();
            }
        }
    }
    // Before admission a wrong certificate is final. After it, it is treated like an
    // outage (the host restarted, or another machine took its address): a guest who may
    // be recording keeps recording and keeps trying until they leave.
    if saw_mismatch && shared.lock().participant_id.is_none() {
        shared.event(GuestEvent::Rejected {
            reason: FINGERPRINT_MISMATCH.into(),
        });
        return Err(Outcome::Ended);
    }
    Err(Outcome::Lost {
        reason: last,
        was_connected: false,
    })
}

async fn session(shared: &Arc<Shared>) -> Outcome {
    let conn = match dial(shared).await {
        Ok(conn) => conn,
        Err(outcome) => return outcome,
    };
    let lost = |reason: String| Outcome::Lost {
        reason,
        was_connected: false,
    };
    let Ok((mut send, mut recv)) = conn.open_bi().await else {
        return lost("Kontrol kanalı açılamadı.".into());
    };
    let (participant_id, resume) = {
        let st = shared.lock();
        (st.participant_id, st.resume.clone())
    };
    let hello = ControlMsg::Hello {
        room_id: shared.invite.room_id.clone(),
        token: shared.invite.token.clone(),
        participant_id,
        resume,
        name: shared.name.clone(),
    };
    if proto::write_frame(&mut send, &hello).await.is_err() {
        return lost("Host'a yazılamadı.".into());
    }
    let first = match tokio::time::timeout(CONNECT_TIMEOUT, proto::read_frame(&mut recv)).await {
        Ok(Ok(msg)) => msg,
        _ => return lost("Host yanıt vermedi.".into()),
    };
    let state = match first {
        ControlMsg::Welcome {
            participant_id,
            state,
            resume,
        } => {
            {
                let mut st = shared.lock();
                st.participant_id = Some(participant_id);
                st.resume = Some(resume);
            }
            shared.event(GuestEvent::Connected { participant_id });
            state
        }
        ControlMsg::Rejected { reason } => {
            shared.event(GuestEvent::Rejected { reason });
            return Outcome::Ended;
        }
        _ => return lost("Host beklenmeyen bir yanıt verdi.".into()),
    };
    shared.event(if state == "admitted" {
        GuestEvent::Admitted
    } else {
        GuestEvent::Waiting
    });

    let (tx, mut rx) = unbounded_channel::<ControlMsg>();
    {
        let mut st = shared.lock();
        st.conn = Some(conn.clone());
        st.tx = Some(tx.clone());
        if st.muted {
            let _ = tx.send(ControlMsg::SetMuted { muted: true });
        }
    }
    let writer = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            if proto::write_frame(&mut send, &msg).await.is_err() {
                break;
            }
        }
    });
    let pinger = {
        let tx = tx.clone();
        tokio::spawn(async move {
            for id in 0u64.. {
                if tx.send(ControlMsg::Ping { id, t0: now_ns() }).is_err() {
                    break;
                }
                let gap = if id < 5 { 200 } else { 1000 };
                tokio::time::sleep(Duration::from_millis(gap)).await;
            }
        })
    };
    let uploader = tokio::spawn(guest_upload::run(
        Arc::clone(shared),
        conn.clone(),
        tx.clone(),
    ));
    let datagrams = {
        let shared = Arc::clone(shared);
        let conn = conn.clone();
        tokio::spawn(async move {
            while let Ok(d) = conn.read_datagram().await {
                if let Some((sender, seq, payload)) = proto::decode_datagram(&d) {
                    push_audio(&mut shared.lock().audio, (sender, seq, payload.to_vec()));
                }
            }
        })
    };

    let outcome = loop {
        let msg = match proto::read_frame(&mut recv).await {
            Ok(msg) => msg,
            Err(e) => {
                let reason = conn
                    .close_reason()
                    .map(|r| r.to_string())
                    .unwrap_or_else(|| e.to_string());
                break Outcome::Lost {
                    reason,
                    was_connected: true,
                };
            }
        };
        let event = match msg {
            ControlMsg::Admitted => GuestEvent::Admitted,
            ControlMsg::Removed => {
                shared.event(GuestEvent::Removed);
                break Outcome::Ended;
            }
            ControlMsg::Rejected { reason } => {
                shared.event(GuestEvent::Rejected { reason });
                break Outcome::Ended;
            }
            ControlMsg::Mute => {
                shared.lock().muted = true;
                GuestEvent::Muted
            }
            ControlMsg::Participants { list } => GuestEvent::Participants { list },
            ControlMsg::StartRecording {
                session_id,
                title,
                host_start_ns,
                video_max,
            } => GuestEvent::StartRecording {
                session_id,
                title,
                host_start_ns,
                video_max,
            },
            ControlMsg::StopRecording { session_id } => GuestEvent::StopRecording { session_id },
            ControlMsg::Marker { label } => GuestEvent::Marker { label },
            ControlMsg::Pong { t0, t1, .. } => {
                shared.lock().clock.add(t0, t1, now_ns());
                continue;
            }
            ControlMsg::TransferState { session_id, files } => {
                shared.uploads().on_state(&session_id, &files);
                continue;
            }
            ControlMsg::TransferRestart { session_id, file } => {
                shared.uploads().on_restart(&session_id, &file);
                continue;
            }
            ControlMsg::TransferRefused {
                session_id,
                file,
                refusal,
            } => {
                shared.uploads().on_refused(
                    &session_id,
                    &file,
                    &refusal,
                    std::time::Instant::now(),
                );
                continue;
            }
            _ => continue,
        };
        shared.event(event);
    };
    {
        let mut st = shared.lock();
        st.conn = None;
        st.tx = None;
    }
    pinger.abort();
    uploader.abort();
    datagrams.abort();
    writer.abort();
    if matches!(outcome, Outcome::Ended) {
        shared.ended.store(true, Ordering::SeqCst);
        conn.close(VarInt::from_u32(0), b"done");
    }
    outcome
}
