//! Live rooms through the C API: the host's room, and a guest whose local recording
//! follows the host's commands.

use std::ffi::c_char;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use recorder::clock::now_ns;
use recorder::cpal_source::CpalSource;
use recorder::engine::{RecordConfig, Recorder};
use recorder::manifest::RemoteInfo;
use recorder::sessions;
use recorder::source::{AudioSource, SyntheticSource};
use room::guest::{GuestEvent, RoomGuest, StatusReport};
use room::host::{HostConfig, RoomHost};
use room::invite::Invite;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{FfiResult, arg_str, error_json, guarded, into_c, to_value};

const PUMP_INTERVAL: Duration = Duration::from_millis(50);
const STATUS_INTERVAL: Duration = Duration::from_secs(1);

// ---------------------------------------------------------------- host

pub struct PodcastoRoomHost {
    host: RoomHost,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HostStart {
    /// Socket to listen on; default `0.0.0.0:<port>`.
    #[serde(default)]
    bind: Option<String>,
    /// Port to listen on; 0 or absent lets the system choose.
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    title: String,
    /// Addresses to put in the link; default: this Mac's network addresses.
    #[serde(default)]
    addrs: Option<Vec<String>>,
    /// Guest uploads pause below this much free disk space (default 2 GiB).
    #[serde(default)]
    min_free_bytes: Option<u64>,
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
enum HostCmd {
    Admit {
        participant_id: u32,
    },
    Reject {
        participant_id: u32,
    },
    Remove {
        participant_id: u32,
    },
    Mute {
        participant_id: u32,
    },
    /// `dir`: the host's session folder; guest files go to `dir/konuklar/`.
    StartRecording {
        session_id: String,
        #[serde(default)]
        dir: Option<PathBuf>,
        /// Highest video quality guests may record: `4k`, `1080p` or `off`.
        #[serde(default)]
        video_max: Option<String>,
    },
    StopRecording,
    Marker {
        label: String,
    },
    Invite {
        addrs: Vec<String>,
    },
}

fn default_addrs(host: &RoomHost) -> Vec<String> {
    let local = host.local_addr();
    if !local.ip().is_unspecified() {
        return vec![local.to_string()];
    }
    room::net::lan_addrs()
        .into_iter()
        .map(|ip| format!("{ip}:{}", local.port()))
        .collect()
}

fn host_start(text: &str) -> Result<(PodcastoRoomHost, Value), String> {
    let cfg: HostStart =
        serde_json::from_str(text).map_err(|e| format!("invalid room config: {e}"))?;
    let bind = cfg
        .bind
        .unwrap_or_else(|| format!("0.0.0.0:{}", cfg.port.unwrap_or(0)))
        .parse()
        .map_err(|e| format!("invalid bind address: {e}"))?;
    let host = RoomHost::start(HostConfig {
        bind,
        title: cfg.title,
        min_free_bytes: cfg
            .min_free_bytes
            .unwrap_or(room::host::DEFAULT_MIN_FREE_BYTES),
    })
    .map_err(|e| e.to_string())?;
    let addrs = cfg.addrs.unwrap_or_else(|| default_addrs(&host));
    let info = json!({
        "room_id": host.room_id(),
        "port": host.local_addr().port(),
        "addrs": addrs,
        "link": host.invite(addrs.clone()).to_link(),
    });
    Ok((PodcastoRoomHost { host }, info))
}

/// Opens a room. Returns a handle and writes `{"room_id","port","addrs","link"}` to
/// `*out_json`, or null and `{"error"}`.
///
/// # Safety
/// `config_json` is null or NUL-terminated; `out_json` is null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_room_host_start(
    config_json: *const c_char,
    out_json: *mut *mut c_char,
) -> *mut PodcastoRoomHost {
    // SAFETY: forwarded caller contract.
    let result = catch_unwind(AssertUnwindSafe(|| {
        host_start(unsafe { arg_str(config_json, "config") }?)
    }));
    finish_start(result, out_json)
}

fn finish_start<T>(
    result: std::thread::Result<Result<(T, Value), String>>,
    out_json: *mut *mut c_char,
) -> *mut T {
    let (handle, info) = match result {
        Ok(Ok((h, info))) => (Box::into_raw(Box::new(h)), info),
        Ok(Err(message)) => (ptr::null_mut(), error_json(message)),
        Err(_) => (
            ptr::null_mut(),
            error_json("internal error (panic) while starting"),
        ),
    };
    if !out_json.is_null() {
        // SAFETY: caller guarantees a writable pointer when non-null.
        unsafe { *out_json = into_c(&info) };
    }
    handle
}

/// # Safety
/// `h` is null or a live handle.
unsafe fn host_ref<'a>(h: *mut PodcastoRoomHost) -> Result<&'a RoomHost, String> {
    // SAFETY: per contract.
    unsafe { h.as_ref() }
        .map(|h| &h.host)
        .ok_or_else(|| "room handle is null".to_string())
}

/// Runs a host command (`{"cmd": "admit", "participant_id": 1}` …): `{}`, or
/// `{"host_start_ns"}` for `start_recording`, `{"link"}` for `invite`.
///
/// # Safety
/// `h` is null or a live handle; `cmd_json` is null or NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_room_host_command(
    h: *mut PodcastoRoomHost,
    cmd_json: *const c_char,
) -> *mut c_char {
    guarded(|| {
        // SAFETY: forwarded caller contract.
        let host = unsafe { host_ref(h) }?;
        let text = unsafe { arg_str(cmd_json, "command") }?;
        let cmd: HostCmd =
            serde_json::from_str(text).map_err(|e| format!("invalid room command: {e}"))?;
        Ok(match cmd {
            HostCmd::Admit { participant_id } => {
                host.admit(participant_id);
                json!({})
            }
            HostCmd::Reject { participant_id } => {
                host.reject(participant_id);
                json!({})
            }
            HostCmd::Remove { participant_id } => {
                host.remove(participant_id);
                json!({})
            }
            HostCmd::Mute { participant_id } => {
                host.mute(participant_id);
                json!({})
            }
            HostCmd::StartRecording {
                session_id,
                dir,
                video_max,
            } => {
                if let Some(v) = &video_max
                    && !VIDEO_PRESETS.contains(&v.as_str())
                {
                    return Err(format!("unknown video quality: {v}"));
                }
                host.set_video_max(video_max);
                let host_start_ns = now_ns();
                host.start_recording(&session_id, host_start_ns, dir);
                json!({ "host_start_ns": host_start_ns })
            }
            HostCmd::StopRecording => {
                host.stop_recording();
                json!({})
            }
            HostCmd::Marker { label } => {
                host.marker(&label);
                json!({})
            }
            HostCmd::Invite { addrs } => json!({ "link": host.invite(addrs).to_link() }),
        })
    })
}

/// `{"events":[…], "participants":[…]}`; events are returned once.
///
/// # Safety
/// `h` is null or a live handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_room_host_events(h: *mut PodcastoRoomHost) -> *mut c_char {
    guarded(|| {
        // SAFETY: forwarded caller contract.
        let host = unsafe { host_ref(h) }?;
        Ok(json!({
            "events": to_value(&host.poll_events())?,
            "participants": to_value(&host.participants())?,
        }))
    })
}

/// # Safety
/// `h` is null or a live handle; `data` points to `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_room_host_send_audio(
    h: *mut PodcastoRoomHost,
    seq: u32,
    data: *const u8,
    len: usize,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: forwarded caller contract.
        if let (Ok(host), Some(bytes)) = (unsafe { host_ref(h) }, unsafe { bytes(data, len) }) {
            host.send_audio(seq, bytes);
        }
    }));
}

/// Copies the next received packet into `buf`; returns its length, -1 if none is
/// waiting, -2 if it did not fit (the packet is dropped).
///
/// # Safety
/// `h` is null or a live handle; `buf` has `cap` writable bytes; `sender`/`seq` writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_room_host_recv_audio(
    h: *mut PodcastoRoomHost,
    buf: *mut u8,
    cap: usize,
    sender: *mut u32,
    seq: *mut u32,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: forwarded caller contract.
        let Ok(host) = (unsafe { host_ref(h) }) else {
            return -1;
        };
        unsafe { deliver(host.recv_audio(), buf, cap, sender, seq) }
    }))
    .unwrap_or(-1)
}

/// Closes the room and frees the handle.
///
/// # Safety
/// `h` is null or a live handle; it must not be used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_room_host_close(h: *mut PodcastoRoomHost) {
    if !h.is_null() {
        // SAFETY: came from Box::into_raw.
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(h) })));
    }
}

/// # Safety
/// `data` is null or points to `len` readable bytes.
unsafe fn bytes<'a>(data: *const u8, len: usize) -> Option<&'a [u8]> {
    // SAFETY: per contract.
    (!data.is_null()).then(|| unsafe { std::slice::from_raw_parts(data, len) })
}

/// # Safety
/// `buf` has `cap` writable bytes; `sender` and `seq` are null or writable.
unsafe fn deliver(
    packet: Option<(u32, u32, Vec<u8>)>,
    buf: *mut u8,
    cap: usize,
    sender: *mut u32,
    seq: *mut u32,
) -> i32 {
    let Some((from, n, payload)) = packet else {
        return -1;
    };
    if buf.is_null() || payload.len() > cap {
        return -2;
    }
    // SAFETY: per contract; lengths checked above.
    unsafe {
        ptr::copy_nonoverlapping(payload.as_ptr(), buf, payload.len());
        if !sender.is_null() {
            *sender = from;
        }
        if !seq.is_null() {
            *seq = n;
        }
    }
    payload.len() as i32
}

// ---------------------------------------------------------------- invite

/// `{"addrs","room_id","title"}` of a link, or `{"error"}` (Turkish message).
///
/// # Safety
/// `link` is null or NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_invite_parse(link: *const c_char) -> *mut c_char {
    guarded(|| {
        // SAFETY: forwarded caller contract.
        let invite = Invite::parse(unsafe { arg_str(link, "link") }?).map_err(|e| e.to_string())?;
        Ok(json!({ "addrs": invite.addrs, "room_id": invite.room_id, "title": invite.title }))
    })
}

// ---------------------------------------------------------------- guest

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct GuestCfg {
    link: String,
    name: String,
    sessions_root: PathBuf,
    #[serde(default)]
    device: Option<String>,
    #[serde(default)]
    synthetic: Option<u16>,
    #[serde(default)]
    allow_silence: bool,
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
enum GuestCmd {
    SetMuted {
        muted: bool,
    },
    /// Stops the local recording without the host (e.g. the host is unreachable).
    StopRecording,
    Leave,
    /// The guest's consent to record video; takes started later promise video.
    SetVideo {
        enabled: bool,
    },
    /// The app's video state for the host's guest list (`None` clears it).
    VideoStatus {
        #[serde(default)]
        text: Option<String>,
    },
}

/// Video quality values the room carries.
const VIDEO_PRESETS: [&str; 3] = ["4k", "1080p", "off"];

#[derive(Default)]
struct Outbox {
    events: Vec<Value>,
    recording: Option<Value>,
    /// The latest upload progress, for the guest's call screen.
    transfer: Option<Value>,
}

pub struct PodcastoRoomGuest {
    guest: Arc<RoomGuest>,
    outbox: Arc<Mutex<Outbox>>,
    commands: Sender<GuestCmd>,
    stop: Arc<AtomicBool>,
    pump: Option<JoinHandle<()>>,
}

impl Drop for PodcastoRoomGuest {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(pump) = self.pump.take() {
            let _ = pump.join();
        }
        self.guest.leave();
    }
}

/// The local recording made on the host's command. Lives on the pump thread only
/// (audio sources are not `Send`).
struct Active {
    session_id: String,
    dir: PathBuf,
    recorder: Recorder,
    last_report: Instant,
    /// The host's cap for this take.
    video_max: Option<String>,
    /// This take promised video (the guest had consented when it started).
    video: bool,
}

struct Pump {
    cfg: GuestCfg,
    room_id: String,
    guest: Arc<RoomGuest>,
    outbox: Arc<Mutex<Outbox>>,
    active: Option<Active>,
    /// The guest's video consent.
    video: bool,
    /// The app's latest video state, sent with every status report.
    video_text: Option<String>,
}

impl Pump {
    fn emit(&self, event: Value) {
        self.outbox
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .events
            .push(event);
    }

    fn report(
        &self,
        session_id: &str,
        elapsed: u64,
        dropped: u64,
        failure: Option<String>,
        state: &str,
    ) {
        self.guest.report_status(StatusReport {
            session_id: session_id.to_string(),
            elapsed_frames: elapsed,
            dropped_frames: dropped,
            failure,
            state: state.to_string(),
            video: self.video_text.clone(),
        });
    }

    fn start(
        &mut self,
        session_id: String,
        title: String,
        host_start_ns: u64,
        video_max: Option<String>,
    ) {
        if self
            .active
            .as_ref()
            .is_some_and(|a| a.session_id == session_id)
        {
            return; // Reconnected during the same recording: keep going.
        }
        self.stop_active();
        match self.open(&session_id, &title, host_start_ns, video_max) {
            Ok(active) => {
                self.emit(json!({
                    "type": "recording_started",
                    "session_id": session_id,
                    "dir": active.dir,
                    "video_max": active.video_max,
                    "video": active.video,
                }));
                self.report(&session_id, 0, 0, None, "recording");
                // The take goes to the host while it records.
                self.guest.upload(&session_id, active.dir.clone());
                self.active = Some(active);
            }
            Err(message) => {
                self.emit(json!({ "type": "recording_error", "session_id": session_id, "message": message }));
                self.report(&session_id, 0, 0, Some(message), "failed");
            }
        }
    }

    fn open(
        &self,
        session_id: &str,
        title: &str,
        host_start_ns: u64,
        video_max: Option<String>,
    ) -> Result<Active, String> {
        // No video when the host turned it off for this take.
        let video = self.video && video_max.as_deref() != Some("off");
        let source: Box<dyn AudioSource> = match self.cfg.synthetic {
            Some(0) => return Err("synthetic needs at least 1 channel".into()),
            Some(n) => Box::new(SyntheticSource::new(n)),
            None => {
                Box::new(CpalSource::open(self.cfg.device.as_deref()).map_err(|e| e.to_string())?)
            }
        };
        let channels = source.channels();
        let name = self.cfg.name.trim();
        let labels = match (channels, name.is_empty()) {
            (_, true) => Vec::new(),
            (1, false) => vec![name.to_string()],
            (n, false) => (1..=n).map(|i| format!("{name} {i}")).collect(),
        };
        let folder = sessions::folder_name(&format!("{title} (konuk)"), sessions::local_now());
        let dir = sessions::unique_dir(&self.cfg.sessions_root, &folder);
        let participant_id = self.guest.participant_id().unwrap_or(0);
        let recorder = Recorder::start(
            source,
            RecordConfig {
                out_dir: dir.clone(),
                title: Some(title.to_string()).filter(|t| !t.is_empty()),
                labels,
                remote: Some(RemoteInfo {
                    room_id: self.room_id.clone(),
                    participant_id,
                    host_start_ns,
                    clock_offset_ns: None,
                    clock_rtt_ns: None,
                    clock_log: Vec::new(),
                }),
                silence_timeout: if self.cfg.allow_silence {
                    None
                } else {
                    RecordConfig::default().silence_timeout
                },
                video,
                ..RecordConfig::default()
            },
        )
        .map_err(|e| e.to_string())?;
        if let Some(o) = self.guest.clock_offset() {
            recorder.set_remote_clock(o.offset_ns, o.rtt_ns);
        }
        Ok(Active {
            session_id: session_id.to_string(),
            dir,
            recorder,
            last_report: Instant::now(),
            video_max,
            video,
        })
    }

    fn stop_active(&mut self) {
        let Some(active) = self.active.take() else {
            return;
        };
        let status = active.recorder.status();
        let summary = active.recorder.stop();
        // Final (finished or failed): what is on disk is what the host gets.
        self.guest.finish_upload(&active.session_id);
        let (state, failure, value) = match &summary {
            Ok(s) => (
                match s.state {
                    recorder::manifest::SessionState::Finished => "finished",
                    _ => "failed",
                },
                s.stop_reason.clone(),
                to_value(s).unwrap_or(Value::Null),
            ),
            Err(e) => (
                "failed",
                Some(e.to_string()),
                json!({ "error": e.to_string() }),
            ),
        };
        let frames = summary
            .as_ref()
            .map(|s| s.frames_written)
            .unwrap_or(status.frames_written);
        self.report(
            &active.session_id,
            frames,
            status.dropped_frames,
            failure,
            state,
        );
        self.emit(json!({
            "type": "recording_stopped",
            "session_id": active.session_id,
            "dir": active.dir,
            "summary": value,
        }));
    }

    fn on_event(&mut self, event: &GuestEvent) {
        match event {
            GuestEvent::StartRecording {
                session_id,
                title,
                host_start_ns,
                video_max,
            } => self.start(
                session_id.clone(),
                title.clone(),
                *host_start_ns,
                video_max.clone(),
            ),
            // The host sends this only when it is not recording (live, or on reconnect with
            // the last take it stopped). Whatever runs here, possibly an earlier take missed
            // while offline, has ended at the host too.
            GuestEvent::StopRecording { .. } => self.stop_active(),
            GuestEvent::Removed => self.stop_active(),
            GuestEvent::Marker { label } => {
                if let Some(a) = &self.active {
                    a.recorder.add_marker(label);
                }
            }
            _ => {}
        }
    }

    fn tick(&mut self) {
        for event in self.guest.poll_events() {
            self.on_event(&event);
            let value = to_value(&event).unwrap_or(Value::Null);
            if matches!(event, GuestEvent::TransferProgress { .. }) {
                self.outbox
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .transfer = Some(value.clone());
            }
            self.emit(value);
        }
        let mut self_stopped = false;
        if let Some(a) = &mut self.active {
            if let Some(o) = self.guest.clock_offset() {
                a.recorder.set_remote_clock(o.offset_ns, o.rtt_ns);
            }
            let status = a.recorder.status();
            if !status.running {
                self_stopped = true;
            } else if a.last_report.elapsed() >= STATUS_INTERVAL {
                a.last_report = Instant::now();
                let (sid, elapsed, dropped, failure) = (
                    a.session_id.clone(),
                    status.timeline_frames,
                    status.dropped_frames,
                    status.failure.clone(),
                );
                self.report(&sid, elapsed, dropped, failure, "recording");
            }
            if let Some(a) = &self.active {
                let snapshot = json!({
                    "session_id": a.session_id,
                    "dir": a.dir,
                    "status": to_value(&status).unwrap_or(Value::Null),
                    "video_max": a.video_max,
                    "video": a.video,
                });
                self.outbox
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .recording = Some(snapshot);
            }
        }
        if self_stopped {
            self.stop_active();
        }
        if self.active.is_none() {
            self.outbox
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .recording = None;
        }
    }

    fn run(mut self, commands: Receiver<GuestCmd>, stop: Arc<AtomicBool>) {
        while !stop.load(Ordering::SeqCst) {
            loop {
                match commands.try_recv() {
                    Ok(GuestCmd::StopRecording) => self.stop_active(),
                    Ok(GuestCmd::Leave) => {
                        self.stop_active();
                        self.guest.leave();
                    }
                    Ok(GuestCmd::SetMuted { muted }) => self.guest.set_muted(muted),
                    Ok(GuestCmd::SetVideo { enabled }) => self.video = enabled,
                    Ok(GuestCmd::VideoStatus { text }) => {
                        self.video_text = text;
                        // Sent at once, not at the next periodic report.
                        if let Some(a) = &mut self.active {
                            a.last_report = Instant::now() - STATUS_INTERVAL;
                        }
                    }
                    Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
                }
            }
            self.tick();
            std::thread::sleep(PUMP_INTERVAL);
        }
        // Closing the app finalizes a running recording; it never leaves it half-written.
        self.stop_active();
    }
}

fn guest_join(text: &str) -> Result<(PodcastoRoomGuest, Value), String> {
    let cfg: GuestCfg =
        serde_json::from_str(text).map_err(|e| format!("invalid join config: {e}"))?;
    let invite = Invite::parse(&cfg.link).map_err(|e| e.to_string())?;
    let info = json!({ "room_id": invite.room_id, "title": invite.title, "addrs": invite.addrs });
    let room_id = invite.room_id.clone();
    let guest = Arc::new(RoomGuest::connect(invite, cfg.name.trim().to_string()));
    let outbox = Arc::new(Mutex::new(Outbox::default()));
    let stop = Arc::new(AtomicBool::new(false));
    let (commands, rx) = channel();
    let stop_flag = Arc::clone(&stop);
    let (pump_guest, pump_outbox) = (Arc::clone(&guest), Arc::clone(&outbox));
    let pump = std::thread::Builder::new()
        .name("podcasto-guest".into())
        .spawn(move || {
            // Built on its own thread: the recorder it will own is not `Send`.
            Pump {
                cfg,
                room_id,
                guest: pump_guest,
                outbox: pump_outbox,
                active: None,
                video: false,
                video_text: None,
            }
            .run(rx, stop_flag)
        })
        .map_err(|e| e.to_string())?;
    Ok((
        PodcastoRoomGuest {
            guest,
            outbox,
            commands,
            stop,
            pump: Some(pump),
        },
        info,
    ))
}

/// Joins a room from an invite link. Config: `{"link","name","sessions_root","device"?,
/// "synthetic"?,"allow_silence"?}`. Returns a handle and `{"room_id","title","addrs"}`,
/// or null and `{"error"}`.
///
/// # Safety
/// `config_json` is null or NUL-terminated; `out_json` is null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_room_guest_join(
    config_json: *const c_char,
    out_json: *mut *mut c_char,
) -> *mut PodcastoRoomGuest {
    // SAFETY: forwarded caller contract.
    let result = catch_unwind(AssertUnwindSafe(|| {
        guest_join(unsafe { arg_str(config_json, "config") }?)
    }));
    finish_start(result, out_json)
}

/// # Safety
/// `h` is null or a live handle.
unsafe fn guest_ref<'a>(h: *mut PodcastoRoomGuest) -> Result<&'a PodcastoRoomGuest, String> {
    // SAFETY: per contract.
    unsafe { h.as_ref() }.ok_or_else(|| "room handle is null".to_string())
}

/// `{"cmd":"set_muted","muted":true}`, `{"cmd":"stop_recording"}`, `{"cmd":"leave"}` → `{}`.
///
/// # Safety
/// `h` is null or a live handle; `cmd_json` is null or NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_room_guest_command(
    h: *mut PodcastoRoomGuest,
    cmd_json: *const c_char,
) -> *mut c_char {
    guarded(|| -> FfiResult {
        // SAFETY: forwarded caller contract.
        let g = unsafe { guest_ref(h) }?;
        let text = unsafe { arg_str(cmd_json, "command") }?;
        let cmd: GuestCmd =
            serde_json::from_str(text).map_err(|e| format!("invalid guest command: {e}"))?;
        if let GuestCmd::SetMuted { muted } = &cmd {
            // Applied at once so the next audio frame already respects it.
            g.guest.set_muted(*muted);
        }
        g.commands
            .send(cmd)
            .map_err(|_| "the room connection is closed".to_string())?;
        Ok(json!({}))
    })
}

/// `{"events":[…], "recording": {"session_id","dir","status"} | null, "transfer":
/// {"session_id","acked_bytes","total_bytes","done","failure"} | null, "pending", "muted",
/// "participant_id", "clock": {"offset_ns","rtt_ns"} | null}`.
///
/// # Safety
/// `h` is null or a live handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_room_guest_events(h: *mut PodcastoRoomGuest) -> *mut c_char {
    guarded(|| {
        // SAFETY: forwarded caller contract.
        let g = unsafe { guest_ref(h) }?;
        let (events, recording, transfer) = {
            let mut out = g.outbox.lock().unwrap_or_else(|e| e.into_inner());
            (
                std::mem::take(&mut out.events),
                out.recording.clone(),
                out.transfer.clone(),
            )
        };
        Ok(json!({
            "events": events,
            "recording": recording,
            "transfer": transfer,
            "pending": g.guest.transfers_pending(),
            "muted": g.guest.is_muted(),
            "participant_id": g.guest.participant_id(),
            "clock": g.guest.clock_offset(),
        }))
    })
}

/// # Safety
/// `h` is null or a live handle; `data` points to `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_room_guest_send_audio(
    h: *mut PodcastoRoomGuest,
    seq: u32,
    data: *const u8,
    len: usize,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: forwarded caller contract.
        if let (Ok(g), Some(bytes)) = (unsafe { guest_ref(h) }, unsafe { bytes(data, len) }) {
            g.guest.send_audio(seq, bytes);
        }
    }));
}

/// Like [`podcasto_room_host_recv_audio`]; sender 0 is the host.
///
/// # Safety
/// `h` is null or a live handle; `buf` has `cap` writable bytes; `sender`/`seq` writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_room_guest_recv_audio(
    h: *mut PodcastoRoomGuest,
    buf: *mut u8,
    cap: usize,
    sender: *mut u32,
    seq: *mut u32,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: forwarded caller contract.
        let Ok(g) = (unsafe { guest_ref(h) }) else {
            return -1;
        };
        unsafe { deliver(g.guest.recv_audio(), buf, cap, sender, seq) }
    }))
    .unwrap_or(-1)
}

/// Leaves the room, finalizes a running local recording and frees the handle.
///
/// # Safety
/// `h` is null or a live handle; it must not be used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_room_guest_close(h: *mut PodcastoRoomGuest) {
    if !h.is_null() {
        // SAFETY: came from Box::into_raw.
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(h) })));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_for_a_later_take_stops_a_recording_missed_while_offline() {
        let tmp = tempfile::tempdir().unwrap();
        let host = RoomHost::start(HostConfig {
            bind: "127.0.0.1:0".parse().unwrap(),
            title: "t".into(),
            min_free_bytes: 0,
        })
        .unwrap();
        let invite = host.invite(vec![host.local_addr().to_string()]);
        let mut pump = Pump {
            cfg: GuestCfg {
                link: String::new(),
                name: "Deniz".into(),
                sessions_root: tmp.path().into(),
                device: None,
                synthetic: Some(1),
                allow_silence: true,
            },
            room_id: "r".into(),
            guest: Arc::new(RoomGuest::connect(invite, "Deniz".into())),
            outbox: Arc::default(),
            active: None,
            video: false,
            video_text: None,
        };
        pump.on_event(&GuestEvent::StartRecording {
            session_id: "A".into(),
            title: "T".into(),
            host_start_ns: 1,
            video_max: None,
        });
        assert!(pump.active.is_some());
        // Offline through the end of A and a whole take B: on reconnect the host only
        // reports that B stopped. Nothing is recording at the host, so A must stop.
        pump.on_event(&GuestEvent::StopRecording {
            session_id: "B".into(),
        });
        assert!(pump.active.is_none());
    }
}
