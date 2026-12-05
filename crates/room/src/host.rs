//! The room on the host's Mac: admits guests, relays live audio, runs the recording.

use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use quinn::{Connection, VarInt};
use serde::Serialize;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::mpsc::{Sender, channel};

use crate::host_upload::{HostUploads, Reply, Uploader, disk_free};
use crate::invite::Invite;
use crate::proto::{self, ControlMsg, MAX_AUDIO_PAYLOAD, ParticipantInfo};
use crate::tls::RoomCert;
use crate::transfer::Refusal;
use crate::{RoomError, now_ns, push_audio, runtime};

const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
/// One chunk (≤ 1 MiB) must arrive within this.
const CHUNK_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_NAME_CHARS: usize = 60;
/// Control messages waiting for one guest. A guest that lets this fill up is not reading
/// its control stream; it is disconnected instead of growing the host's memory.
const CONTROL_QUEUE: usize = 1024;
/// Participant id of the host itself in audio datagrams.
pub const HOST_ID: u32 = 0;

pub struct HostConfig {
    pub bind: SocketAddr,
    pub title: String,
    /// Guest uploads pause while the session disk has less free space than this.
    pub min_free_bytes: u64,
}

/// Free space kept for the host's own recording: 2 GiB.
pub const DEFAULT_MIN_FREE_BYTES: u64 = 2 << 30;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HostEvent {
    GuestWaiting {
        participant_id: u32,
        name: String,
    },
    GuestAdmitted {
        participant_id: u32,
    },
    /// Left the room for good: rejected, removed, or disconnected while waiting.
    GuestLeft {
        participant_id: u32,
    },
    /// An admitted guest lost the connection; they keep recording and come back.
    GuestDisconnected {
        participant_id: u32,
    },
    GuestReconnected {
        participant_id: u32,
    },
    GuestMuted {
        participant_id: u32,
        muted: bool,
    },
    GuestStatus {
        participant_id: u32,
        session_id: String,
        elapsed_frames: u64,
        dropped_frames: u64,
        failure: Option<String>,
        state: String,
        video: Option<String>,
    },
    /// A guest's files for a take: `receiving`, `audio_done` (tracks and `session.json`
    /// verified, promised video still coming), `done` (everything verified) or `refused`
    /// (with the reason).
    GuestTransfer {
        participant_id: u32,
        session_id: String,
        received_bytes: u64,
        files_done: u32,
        files_total: u32,
        state: String,
        message: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PState {
    Waiting,
    Admitted,
    Disconnected,
}

impl PState {
    fn as_str(self) -> &'static str {
        match self {
            PState::Waiting => "waiting",
            PState::Admitted => "admitted",
            PState::Disconnected => "disconnected",
        }
    }
}

struct Participant {
    name: String,
    state: PState,
    muted: bool,
    conn: Option<Connection>,
    tx: Option<Sender<ControlMsg>>,
    /// Secret the guest must show to come back as this participant.
    resume: String,
}

impl Participant {
    fn send(&self, msg: ControlMsg) {
        if let (Some(tx), Some(conn)) = (&self.tx, &self.conn) {
            queue(tx, conn, msg);
        }
    }

    fn is_conn(&self, conn: &Connection) -> bool {
        self.conn
            .as_ref()
            .is_some_and(|c| c.stable_id() == conn.stable_id())
    }
}

#[derive(Clone)]
struct Recording {
    session_id: String,
    host_start_ns: u64,
    video_max: Option<String>,
}

#[derive(Default)]
struct State {
    participants: BTreeMap<u32, Participant>,
    next_pid: u32,
    recording: Option<Recording>,
    last_stopped: Option<String>,
    /// Video quality cap sent with the next StartRecording.
    video_max: Option<String>,
    events: Vec<HostEvent>,
    audio: VecDeque<(u32, u32, Vec<u8>)>,
}

impl State {
    fn list(&self) -> Vec<ParticipantInfo> {
        self.participants
            .iter()
            .map(|(id, p)| ParticipantInfo {
                participant_id: *id,
                name: p.name.clone(),
                state: p.state.as_str().to_string(),
                muted: p.muted,
            })
            .collect()
    }

    fn broadcast_participants(&self) {
        let list = self.list();
        for p in self
            .participants
            .values()
            .filter(|p| p.state == PState::Admitted)
        {
            p.send(ControlMsg::Participants { list: list.clone() });
        }
    }
}

struct Shared {
    room_id: String,
    token: String,
    title: String,
    state: Mutex<State>,
    uploads: HostUploads,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A running room. Dropping it closes every connection.
pub struct RoomHost {
    rt: Option<tokio::runtime::Runtime>,
    endpoint: quinn::Endpoint,
    shared: Arc<Shared>,
    fingerprint: [u8; 32],
    local_addr: SocketAddr,
}

fn random_id(len: usize) -> String {
    use rand::Rng;
    const ALPHABET: &[u8] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let mut rng = rand::rng();
    (0..len)
        .map(|_| ALPHABET[rng.random_range(0..ALPHABET.len())] as char)
        .collect()
}

impl RoomHost {
    pub fn start(cfg: HostConfig) -> Result<RoomHost, RoomError> {
        let cert = RoomCert::generate()?;
        let rt = runtime()?;
        let endpoint = {
            let _guard = rt.enter();
            quinn::Endpoint::server(cert.server_config()?, cfg.bind)?
        };
        let local_addr = endpoint.local_addr()?;
        let shared = Arc::new(Shared {
            room_id: random_id(10),
            token: random_id(24),
            title: cfg.title,
            uploads: HostUploads::new(cfg.min_free_bytes, disk_free),
            state: Mutex::new(State {
                next_pid: 1,
                ..State::default()
            }),
        });
        let accept_ep = endpoint.clone();
        let accept_shared = Arc::clone(&shared);
        rt.spawn(async move {
            while let Some(incoming) = accept_ep.accept().await {
                let shared = Arc::clone(&accept_shared);
                tokio::spawn(async move {
                    if let Ok(conn) = incoming.await {
                        serve(shared, conn).await;
                    }
                });
            }
        });
        Ok(RoomHost {
            rt: Some(rt),
            endpoint,
            shared,
            fingerprint: cert.fingerprint,
            local_addr,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn room_id(&self) -> &str {
        &self.shared.room_id
    }

    /// The link to send to guests; `addrs` are `host:port` strings to try in order.
    pub fn invite(&self, addrs: Vec<String>) -> Invite {
        Invite {
            addrs,
            room_id: self.shared.room_id.clone(),
            token: self.shared.token.clone(),
            fingerprint: self.fingerprint,
            title: self.shared.title.clone(),
        }
    }

    pub fn participants(&self) -> Vec<ParticipantInfo> {
        self.shared.lock().list()
    }

    pub fn admit(&self, pid: u32) {
        let mut st = self.shared.lock();
        let recording = st.recording.clone();
        let Some(p) = st.participants.get_mut(&pid) else {
            return;
        };
        if p.state != PState::Waiting {
            return;
        }
        p.state = PState::Admitted;
        p.send(ControlMsg::Admitted);
        let name = p.name.clone();
        if let Some(r) = &recording {
            p.send(self.start_msg(r));
        }
        st.events.push(HostEvent::GuestAdmitted {
            participant_id: pid,
        });
        st.broadcast_participants();
        drop(st);
        if let Some(r) = recording {
            self.shared.uploads.expect(pid, &name, &r.session_id);
        }
    }

    pub fn reject(&self, pid: u32) {
        self.drop_participant(
            pid,
            ControlMsg::Rejected {
                reason: "Host katılımınızı onaylamadı.".into(),
            },
        );
    }

    /// Takes the guest out of the room. Their local files stay on their Mac.
    pub fn remove(&self, pid: u32) {
        self.drop_participant(pid, ControlMsg::Removed);
    }

    fn drop_participant(&self, pid: u32, msg: ControlMsg) {
        let mut st = self.shared.lock();
        let Some(p) = st.participants.remove(&pid) else {
            return;
        };
        p.send(msg);
        if let (Some(conn), Some(rt)) = (p.conn, &self.rt) {
            // Give the last control frame time to leave before closing.
            rt.spawn(async move {
                tokio::time::sleep(Duration::from_millis(300)).await;
                conn.close(VarInt::from_u32(0), b"removed");
            });
        }
        st.events.push(HostEvent::GuestLeft {
            participant_id: pid,
        });
        st.broadcast_participants();
    }

    /// Mutes the guest's live audio. Only the guest can unmute.
    pub fn mute(&self, pid: u32) {
        let mut st = self.shared.lock();
        let Some(p) = st.participants.get_mut(&pid) else {
            return;
        };
        if p.muted {
            return;
        }
        p.muted = true;
        p.send(ControlMsg::Mute);
        st.events.push(HostEvent::GuestMuted {
            participant_id: pid,
            muted: true,
        });
        st.broadcast_participants();
    }

    fn start_msg(&self, r: &Recording) -> ControlMsg {
        ControlMsg::StartRecording {
            session_id: r.session_id.clone(),
            title: self.shared.title.clone(),
            host_start_ns: r.host_start_ns,
            video_max: r.video_max.clone(),
        }
    }

    /// Highest video quality guests may record in later takes (`4k`, `1080p`, `off`).
    pub fn set_video_max(&self, video_max: Option<String>) {
        self.shared.lock().video_max = video_max;
    }

    /// Every admitted guest starts recording locally (and guests admitted later, too).
    /// Their files for this take are uploaded into `dir/konuklar/` (none: not accepted).
    pub fn start_recording(&self, session_id: &str, host_start_ns: u64, dir: Option<PathBuf>) {
        self.shared.uploads.set_session_dir(session_id, dir);
        let mut st = self.shared.lock();
        let r = Recording {
            session_id: session_id.to_string(),
            host_start_ns,
            video_max: st.video_max.clone(),
        };
        let mut expected = Vec::new();
        for (pid, p) in st
            .participants
            .iter()
            .filter(|(_, p)| p.state == PState::Admitted)
        {
            p.send(self.start_msg(&r));
            expected.push((*pid, p.name.clone()));
        }
        st.recording = Some(r);
        drop(st);
        for (pid, name) in expected {
            self.shared.uploads.expect(pid, &name, session_id);
        }
    }

    pub fn stop_recording(&self) {
        let mut st = self.shared.lock();
        let Some(r) = st.recording.take() else { return };
        for p in st
            .participants
            .values()
            .filter(|p| p.state == PState::Admitted)
        {
            p.send(ControlMsg::StopRecording {
                session_id: r.session_id.clone(),
            });
        }
        st.last_stopped = Some(r.session_id);
    }

    /// Changes the free-space reserve for guest uploads.
    pub fn set_min_free_bytes(&self, bytes: u64) {
        self.shared.uploads.set_min_free(bytes);
    }

    pub fn marker(&self, label: &str) {
        let st = self.shared.lock();
        for p in st
            .participants
            .values()
            .filter(|p| p.state == PState::Admitted)
        {
            p.send(ControlMsg::Marker {
                label: label.to_string(),
            });
        }
    }

    /// Sends the host's own Opus packet to every admitted guest.
    pub fn send_audio(&self, seq: u32, payload: &[u8]) {
        if payload.len() > MAX_AUDIO_PAYLOAD {
            return;
        }
        let datagram = proto::encode_datagram(HOST_ID, seq, payload);
        let st = self.shared.lock();
        for p in st
            .participants
            .values()
            .filter(|p| p.state == PState::Admitted)
        {
            if let Some(conn) = &p.conn {
                let _ = conn.send_datagram(datagram.clone());
            }
        }
    }

    pub fn poll_events(&self) -> Vec<HostEvent> {
        std::mem::take(&mut self.shared.lock().events)
    }

    /// Next guest packet: `(participant_id, seq, opus)`.
    pub fn recv_audio(&self) -> Option<(u32, u32, Vec<u8>)> {
        self.shared.lock().audio.pop_front()
    }
}

impl Drop for RoomHost {
    fn drop(&mut self) {
        self.endpoint
            .close(VarInt::from_u32(0), b"host closed the room");
        if let Some(rt) = self.rt.take() {
            rt.shutdown_background();
        }
    }
}

/// Queues a control message; a closed channel means the connection is going away (the
/// reconnect catches up), a full one means the guest stopped reading: drop it.
fn queue(tx: &Sender<ControlMsg>, conn: &Connection, msg: ControlMsg) {
    if let Err(TrySendError::Full(_)) = tx.try_send(msg) {
        conn.close(VarInt::from_u32(4), b"control stream not read");
    }
}

fn new_resume_secret() -> String {
    hex::encode(rand::random::<[u8; 16]>())
}

fn clean_name(name: &str) -> String {
    let name: String = name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME_CHARS)
        .collect();
    if name.is_empty() {
        "Konuk".to_string()
    } else {
        name
    }
}

/// Registers a new or returning guest; returns its id and the messages to send first.
fn register(
    shared: &Shared,
    asked: Option<u32>,
    resume: Option<&str>,
    name: &str,
    conn: &Connection,
    tx: &Sender<ControlMsg>,
) -> u32 {
    let mut st = shared.lock();
    let recording = st.recording.clone();
    let last_stopped = st.last_stopped.clone();
    // Coming back as an existing participant needs that participant's secret; anyone else
    // with the link (whose token is shared) is a new guest who waits for admission.
    if let Some(pid) = asked
        && let Some(p) = st.participants.get_mut(&pid)
        && resume.is_some_and(|r| r == p.resume)
    {
        let was = p.state;
        if let Some(old) = p.conn.replace(conn.clone())
            && old.stable_id() != conn.stable_id()
        {
            old.close(VarInt::from_u32(5), b"replaced by a newer connection");
        }
        p.tx = Some(tx.clone());
        p.state = if was == PState::Waiting {
            PState::Waiting
        } else {
            PState::Admitted
        };
        p.send(ControlMsg::Welcome {
            participant_id: pid,
            state: p.state.as_str().into(),
            resume: p.resume.clone(),
        });
        if p.state == PState::Admitted {
            if p.muted {
                p.send(ControlMsg::Mute);
            }
            match (&recording, &last_stopped) {
                (Some(r), _) => p.send(ControlMsg::StartRecording {
                    session_id: r.session_id.clone(),
                    title: shared.title.clone(),
                    host_start_ns: r.host_start_ns,
                    video_max: r.video_max.clone(),
                }),
                (None, Some(last)) => p.send(ControlMsg::StopRecording {
                    session_id: last.clone(),
                }),
                (None, None) => {}
            }
            st.events.push(HostEvent::GuestReconnected {
                participant_id: pid,
            });
            st.broadcast_participants();
        }
        return pid;
    }
    let pid = st.next_pid;
    st.next_pid += 1;
    let p = Participant {
        name: clean_name(name),
        state: PState::Waiting,
        muted: false,
        conn: Some(conn.clone()),
        tx: Some(tx.clone()),
        resume: new_resume_secret(),
    };
    p.send(ControlMsg::Welcome {
        participant_id: pid,
        state: "waiting".into(),
        resume: p.resume.clone(),
    });
    st.events.push(HostEvent::GuestWaiting {
        participant_id: pid,
        name: p.name.clone(),
    });
    st.participants.insert(pid, p);
    pid
}

async fn serve(shared: Arc<Shared>, conn: Connection) {
    let Ok(Ok((mut send, mut recv))) = tokio::time::timeout(HELLO_TIMEOUT, conn.accept_bi()).await
    else {
        conn.close(VarInt::from_u32(1), b"no control stream");
        return;
    };
    let hello = tokio::time::timeout(HELLO_TIMEOUT, proto::read_frame(&mut recv)).await;
    let Ok(Ok(ControlMsg::Hello {
        room_id,
        token,
        participant_id,
        resume,
        name,
    })) = hello
    else {
        conn.close(VarInt::from_u32(1), b"bad hello");
        return;
    };
    if room_id != shared.room_id || token != shared.token {
        let reason =
            "Davet geçersiz ya da bu oda kapandı. Host'tan yeni bir davet isteyin.".to_string();
        let _ = proto::write_frame(&mut send, &ControlMsg::Rejected { reason }).await;
        let _ = send.finish();
        tokio::time::sleep(Duration::from_millis(200)).await;
        conn.close(VarInt::from_u32(2), b"rejected");
        return;
    }
    let (tx, mut rx) = channel::<ControlMsg>(CONTROL_QUEUE);
    let pid = register(
        &shared,
        participant_id,
        resume.as_deref(),
        &name,
        &conn,
        &tx,
    );

    tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            if proto::write_frame(&mut send, &msg).await.is_err() {
                break;
            }
        }
    });
    {
        let shared = Arc::clone(&shared);
        let conn = conn.clone();
        tokio::spawn(async move {
            while let Ok(d) = conn.read_datagram().await {
                relay(&shared, pid, &conn, &d);
            }
        });
    }
    {
        let shared = Arc::clone(&shared);
        let conn = conn.clone();
        let tx = tx.clone();
        tokio::spawn(async move { receive_chunks(shared, pid, conn, tx).await });
    }
    loop {
        match proto::read_frame(&mut recv).await {
            Ok(msg) => handle(&shared, pid, &conn, &tx, msg),
            Err(proto::FrameError::Io(_)) => break,
            Err(_) => {
                // Malformed or oversized: this client is broken, the room is not.
                conn.close(VarInt::from_u32(3), b"protocol error");
                break;
            }
        }
    }
    disconnected(&shared, pid, &conn);
}

fn handle(
    shared: &Arc<Shared>,
    pid: u32,
    conn: &Connection,
    tx: &Sender<ControlMsg>,
    msg: ControlMsg,
) {
    match msg {
        ControlMsg::Ping { id, t0 } => {
            queue(
                tx,
                conn,
                ControlMsg::Pong {
                    id,
                    t0,
                    t1: now_ns(),
                },
            );
        }
        ControlMsg::SetMuted { muted } => {
            let mut st = shared.lock();
            let Some(p) = st.participants.get_mut(&pid).filter(|p| p.is_conn(conn)) else {
                return;
            };
            if p.muted != muted {
                p.muted = muted;
                st.events.push(HostEvent::GuestMuted {
                    participant_id: pid,
                    muted,
                });
                st.broadcast_participants();
            }
        }
        ControlMsg::TransferQuery { session_id } => {
            transfer_step(
                shared,
                pid,
                conn,
                tx,
                session_id.clone(),
                move |up, name| up.query(Uploader { pid, name }, &session_id),
            );
        }
        ControlMsg::TransferFinish {
            session_id,
            file,
            header,
            length,
            sha256,
        } => {
            transfer_step(
                shared,
                pid,
                conn,
                tx,
                session_id.clone(),
                move |up, name| {
                    up.finish(
                        Uploader { pid, name },
                        &session_id,
                        &file,
                        &header,
                        length,
                        &sha256,
                    )
                },
            );
        }
        ControlMsg::RecordingStatus {
            session_id,
            elapsed_frames,
            dropped_frames,
            failure,
            state,
            video,
        } => {
            let mut st = shared.lock();
            if st.participants.get(&pid).is_some_and(|p| p.is_conn(conn)) {
                st.events.push(HostEvent::GuestStatus {
                    participant_id: pid,
                    session_id,
                    elapsed_frames,
                    dropped_frames,
                    failure,
                    state,
                    video,
                });
            }
        }
        _ => {}
    }
}

/// The name of an admitted guest on this connection; others may not upload.
fn admitted_name(shared: &Shared, pid: u32, conn: &Connection) -> Option<String> {
    let st = shared.lock();
    st.participants
        .get(&pid)
        .filter(|p| p.state == PState::Admitted && p.is_conn(conn))
        .map(|p| p.name.clone())
}

fn deliver(shared: &Shared, tx: &Sender<ControlMsg>, conn: &Connection, reply: Reply) {
    for msg in reply.msgs {
        queue(tx, conn, msg);
    }
    if let Some(event) = reply.event {
        shared.lock().events.push(event);
    }
}

fn not_admitted(session_id: String) -> Reply {
    Reply {
        msgs: vec![ControlMsg::TransferRefused {
            session_id,
            file: String::new(),
            refusal: Refusal::NotAdmitted,
        }],
        event: None,
    }
}

/// Runs a transfer step off the async workers (disk I/O, hashing) and sends its reply.
fn transfer_step(
    shared: &Arc<Shared>,
    pid: u32,
    conn: &Connection,
    tx: &Sender<ControlMsg>,
    session_id: String,
    step: impl FnOnce(&HostUploads, &str) -> Reply + Send + 'static,
) {
    let Some(name) = admitted_name(shared, pid, conn) else {
        deliver(shared, tx, conn, not_admitted(session_id));
        return;
    };
    let (shared, conn, tx) = (Arc::clone(shared), conn.clone(), tx.clone());
    tokio::spawn(async move {
        let s = Arc::clone(&shared);
        if let Ok(reply) = tokio::task::spawn_blocking(move || step(&s.uploads, &name)).await {
            deliver(&shared, &tx, &conn, reply);
        }
    });
}

/// Reads chunk streams one after another (in order), storing each before the next.
async fn receive_chunks(shared: Arc<Shared>, pid: u32, conn: Connection, tx: Sender<ControlMsg>) {
    while let Ok(mut recv) = conn.accept_uni().await {
        let chunk = tokio::time::timeout(CHUNK_TIMEOUT, proto::read_chunk(&mut recv)).await;
        let (head, bytes) = match chunk {
            Ok(Ok(c)) => c,
            // A slow link: drop just this stream; the guest asks for counts and resends.
            Err(_) => {
                let _ = recv.stop(VarInt::from_u32(4));
                continue;
            }
            Ok(Err(_)) => {
                conn.close(VarInt::from_u32(3), b"bad chunk");
                return;
            }
        };
        let Some(name) = admitted_name(&shared, pid, &conn) else {
            deliver(&shared, &tx, &conn, not_admitted(head.session_id));
            continue;
        };
        let s = Arc::clone(&shared);
        let reply = tokio::task::spawn_blocking(move || {
            s.uploads.chunk(
                Uploader { pid, name: &name },
                &head.session_id,
                &head.file,
                head.offset,
                &bytes,
            )
        })
        .await;
        if let Ok(reply) = reply {
            deliver(&shared, &tx, &conn, reply);
        }
    }
}

/// Forwards an admitted, unmuted guest's packet to everyone else and to the host app.
fn relay(shared: &Shared, pid: u32, conn: &Connection, d: &[u8]) {
    let Some((_, seq, payload)) = proto::decode_datagram(d) else {
        return;
    };
    if payload.len() > MAX_AUDIO_PAYLOAD {
        return;
    }
    let mut st = shared.lock();
    let allowed = st
        .participants
        .get(&pid)
        .is_some_and(|p| p.state == PState::Admitted && !p.muted && p.is_conn(conn));
    if !allowed {
        return;
    }
    let out = proto::encode_datagram(pid, seq, payload);
    for (other, p) in &st.participants {
        if *other != pid
            && p.state == PState::Admitted
            && let Some(c) = &p.conn
        {
            let _ = c.send_datagram(out.clone());
        }
    }
    push_audio(&mut st.audio, (pid, seq, payload.to_vec()));
}

fn disconnected(shared: &Shared, pid: u32, conn: &Connection) {
    let mut st = shared.lock();
    let Some(p) = st.participants.get_mut(&pid) else {
        return;
    };
    if !p.is_conn(conn) {
        return; // A newer connection replaced this one.
    }
    match p.state {
        PState::Waiting => {
            st.participants.remove(&pid);
            st.events.push(HostEvent::GuestLeft {
                participant_id: pid,
            });
        }
        PState::Admitted | PState::Disconnected => {
            p.state = PState::Disconnected;
            p.conn = None;
            p.tx = None;
            st.events.push(HostEvent::GuestDisconnected {
                participant_id: pid,
            });
        }
    }
    st.broadcast_participants();
}
