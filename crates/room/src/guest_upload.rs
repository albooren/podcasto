//! The guest's side of transfers: one outbox per take, what to send next, and how the
//! host's answers move it along. Driven by an async loop in `guest.rs` while connected.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use quinn::{Connection, SendStream};
use tokio::sync::mpsc::UnboundedSender;

use crate::guest::GuestEvent;
use crate::proto::{self, ChunkHeader, ControlMsg};
use crate::transfer::{Chunk, FileState, Outbox, Refusal, file_finish_info};

/// While the take runs, uploads go at twice the rate its files grow, so a backlog
/// (after a reconnect) catches up without crowding the live call; never below this.
const MIN_PACE: u64 = 64 * 1024;
const QUERY_AGAIN: Duration = Duration::from_secs(2);
const PAUSE_DISK_FULL: Duration = Duration::from_secs(2);
const PAUSE_SHORT: Duration = Duration::from_secs(1);
const FINISH_RETRY: Duration = Duration::from_millis(300);
const IDLE: Duration = Duration::from_millis(50);
const PROGRESS_EVERY: Duration = Duration::from_millis(500);

struct Upload {
    session_id: String,
    outbox: Outbox,
    /// The host's counts were adopted on this connection.
    synced: bool,
    query_at: Option<Instant>,
    paused_until: Option<Instant>,
    finish_retry_at: Option<Instant>,
    failed: Option<String>,
    reported: Option<Reported>,
    added_at: Instant,
    /// Header, length and hash of finished files: hashing gigabytes once is enough.
    finish_cache: HashMap<String, FinishInfo>,
}

pub(crate) type FinishInfo = (Vec<u8>, u64, [u8; 32]);

/// Last progress sent: audio acked/total, video acked/total, audio done, done, failed.
type Reported = ((u64, u64), (u64, u64), bool, bool, bool);

impl Upload {
    /// Bytes per second for the next chunk; `None` once the take is finished.
    fn pace(&self, now: Instant) -> Option<u64> {
        if self.outbox.is_finished() {
            return None;
        }
        let (_, on_disk) = self.outbox.progress();
        let secs = (now - self.added_at).as_secs_f64().max(1.0);
        Some(((2.0 * on_disk as f64 / secs) as u64).max(MIN_PACE))
    }

    fn active(&self, now: Instant) -> bool {
        self.failed.is_none()
            && !self.outbox.all_done()
            && self.paused_until.is_none_or(|t| now >= t)
    }
}

pub(crate) enum Action {
    Idle,
    Query(String),
    Chunk {
        session_id: String,
        chunk: Chunk,
        pace: Option<u64>,
    },
    Finish {
        session_id: String,
        dir: PathBuf,
        file: String,
        cached: Option<FinishInfo>,
    },
}

#[derive(Default)]
pub(crate) struct Uploads {
    list: Vec<Upload>,
    progress_at: Option<Instant>,
}

impl Uploads {
    pub fn add(&mut self, session_id: &str, dir: PathBuf, now: Instant) {
        if self.list.iter().any(|u| u.session_id == session_id) {
            return;
        }
        self.list.push(Upload {
            session_id: session_id.to_string(),
            outbox: Outbox::new(dir),
            synced: false,
            query_at: None,
            paused_until: None,
            finish_retry_at: None,
            failed: None,
            reported: None,
            added_at: now,
            finish_cache: HashMap::new(),
        });
    }

    pub fn finish(&mut self, session_id: &str) {
        if let Some(u) = self.get(session_id) {
            u.outbox.set_finished();
        }
    }

    /// Something still has to reach the host (failed uploads do not count).
    pub fn pending(&self) -> bool {
        self.list
            .iter()
            .any(|u| u.failed.is_none() && !u.outbox.all_done())
    }

    fn get(&mut self, session_id: &str) -> Option<&mut Upload> {
        self.list.iter_mut().find(|u| u.session_id == session_id)
    }

    /// A new connection: the host's counts must be fetched again.
    pub fn reconnected(&mut self) {
        for u in &mut self.list {
            u.synced = false;
            u.query_at = None;
        }
    }

    pub fn on_state(&mut self, session_id: &str, files: &[FileState]) {
        if let Some(u) = self.get(session_id) {
            if u.synced {
                u.outbox.ack(files);
            } else {
                u.outbox.resync(files);
                u.synced = true;
            }
        }
    }

    pub fn on_restart(&mut self, session_id: &str, file: &str) {
        if let Some(u) = self.get(session_id) {
            u.outbox.restart(file);
            // The host saw corrupt data; hash the file again rather than trust the cache.
            u.finish_cache.remove(file);
        }
    }

    pub fn on_refused(&mut self, session_id: &str, file: &str, refusal: &Refusal, now: Instant) {
        let Some(u) = self.get(session_id) else {
            return;
        };
        match refusal {
            Refusal::Incomplete { .. } => {
                // Data the host lacks is resent from its count (overlap is harmless).
                u.outbox.finish_refused(file);
                u.finish_retry_at = Some(now + FINISH_RETRY);
                u.synced = false;
                u.query_at = None;
            }
            Refusal::Gap { .. } => u.synced = false,
            Refusal::DiskFull => {
                u.synced = false;
                u.paused_until = Some(now + PAUSE_DISK_FULL);
            }
            Refusal::NotAdmitted | Refusal::Io { .. } => {
                u.synced = false;
                u.paused_until = Some(now + PAUSE_SHORT);
            }
            other => u.failed = Some(other.message()),
        }
    }

    /// The next thing to do. Reads at most one chunk from disk.
    pub fn next_action(&mut self, now: Instant) -> Action {
        // Video never competes with a live take for the uplink.
        let recording = self.list.iter().any(|u| !u.outbox.is_finished());
        for u in &mut self.list {
            u.outbox.set_allow_video(!recording);
        }
        for u in &mut self.list {
            if !u.active(now) {
                continue;
            }
            if !u.synced {
                if u.query_at.is_none_or(|t| now - t >= QUERY_AGAIN) {
                    u.query_at = Some(now);
                    return Action::Query(u.session_id.clone());
                }
                continue;
            }
            let pace = u.pace(now);
            if let Some(chunk) = u.outbox.next_chunk() {
                return Action::Chunk {
                    session_id: u.session_id.clone(),
                    chunk,
                    pace,
                };
            }
            if u.finish_retry_at.is_none_or(|t| now >= t)
                && let Some(file) = u.outbox.ready_to_finish().into_iter().next()
            {
                u.outbox.mark_finish_sent(&file);
                return Action::Finish {
                    session_id: u.session_id.clone(),
                    dir: u.outbox.dir().to_path_buf(),
                    cached: u.finish_cache.get(&file).cloned(),
                    file,
                };
            }
        }
        Action::Idle
    }

    pub fn cache_finish(&mut self, session_id: &str, file: &str, info: FinishInfo) {
        if let Some(u) = self.get(session_id) {
            u.finish_cache.insert(file.to_string(), info);
        }
    }

    /// The host stopped reading a chunk stream: fetch its counts and go on from there.
    pub fn stream_dropped(&mut self) {
        for u in &mut self.list {
            u.synced = false;
        }
    }

    pub fn finish_failed(&mut self, session_id: &str, file: &str, now: Instant) {
        if let Some(u) = self.get(session_id) {
            u.outbox.finish_refused(file);
            u.finish_retry_at = Some(now + PAUSE_SHORT);
        }
    }

    /// Progress events for uploads whose numbers changed (throttled; always on done).
    pub fn progress(&mut self, now: Instant) -> Vec<GuestEvent> {
        let due = self.progress_at.is_none_or(|t| now - t >= PROGRESS_EVERY);
        let mut out = Vec::new();
        for u in &mut self.list {
            let done = u.outbox.all_done();
            let failed = u.failed.is_some();
            if !due && !done && !failed {
                continue;
            }
            let (acked, total) = u.outbox.progress();
            let (video_acked, video_total) = u.outbox.video_progress();
            let audio_done = u.outbox.audio_done();
            let now_state = (
                (acked, total),
                (video_acked, video_total),
                audio_done,
                done,
                failed,
            );
            if u.reported == Some(now_state) {
                continue;
            }
            u.reported = Some(now_state);
            out.push(GuestEvent::TransferProgress {
                session_id: u.session_id.clone(),
                acked_bytes: acked,
                total_bytes: total,
                video_acked_bytes: video_acked,
                video_total_bytes: video_total,
                audio_done,
                done,
                failure: u.failed.clone(),
            });
        }
        if due {
            self.progress_at = Some(now);
        }
        out
    }
}

/// Access to the guest's uploads, shared with the control-stream reader.
pub(crate) trait UploadHost: Send + Sync + 'static {
    fn uploads(&self) -> std::sync::MutexGuard<'_, Uploads>;
    fn emit(&self, e: GuestEvent);
}

/// Sends chunks and final steps for as long as this connection lasts. At most two
/// chunk streams are in flight, so the host reads each one soon after it was opened.
pub(crate) async fn run<H: UploadHost>(
    host: Arc<H>,
    conn: Connection,
    tx: UnboundedSender<ControlMsg>,
) {
    host.uploads().reconnected();
    let mut in_flight: Option<SendStream> = None;
    loop {
        let now = Instant::now();
        let action = host.uploads().next_action(now);
        let events = host.uploads().progress(now);
        for e in events {
            host.emit(e);
        }
        match action {
            Action::Idle => tokio::time::sleep(IDLE).await,
            Action::Query(session_id) => {
                if tx.send(ControlMsg::TransferQuery { session_id }).is_err() {
                    return;
                }
            }
            Action::Chunk {
                session_id,
                chunk,
                pace,
            } => {
                let len = chunk.bytes.len();
                let Some(send) = send_chunk(&conn, session_id, chunk).await else {
                    return;
                };
                if let Some(previous) = in_flight.replace(send)
                    && !settled(&*host, previous).await
                {
                    return;
                }
                if let Some(rate) = pace {
                    tokio::time::sleep(Duration::from_secs_f64(len as f64 / rate as f64)).await;
                }
            }
            Action::Finish {
                session_id,
                dir,
                file,
                cached,
            } => {
                // The host should hold every byte before it checks the hash.
                if let Some(previous) = in_flight.take()
                    && !settled(&*host, previous).await
                {
                    return;
                }
                let info = match cached {
                    Some(info) => Ok(info),
                    None => {
                        let f = file.clone();
                        match tokio::task::spawn_blocking(move || file_finish_info(&dir, &f)).await
                        {
                            Ok(Ok(info)) => {
                                host.uploads()
                                    .cache_finish(&session_id, &file, info.clone());
                                Ok(info)
                            }
                            _ => Err(()),
                        }
                    }
                };
                let Ok((header, length, sha)) = info else {
                    host.uploads()
                        .finish_failed(&session_id, &file, Instant::now());
                    continue;
                };
                let msg = ControlMsg::TransferFinish {
                    session_id,
                    file,
                    header: hex::encode(header),
                    length,
                    sha256: hex::encode(sha),
                };
                if tx.send(msg).is_err() {
                    return;
                }
            }
        }
    }
}

async fn send_chunk(conn: &Connection, session_id: String, chunk: Chunk) -> Option<SendStream> {
    let header = ChunkHeader {
        session_id,
        file: chunk.file,
        offset: chunk.offset,
        len: chunk.bytes.len() as u32,
    };
    let mut send = conn.open_uni().await.ok()?;
    proto::write_chunk(&mut send, &header, &chunk.bytes)
        .await
        .ok()?;
    send.finish().ok()?;
    Some(send)
}

/// Waits until the host has all of a chunk stream. `false`: the connection is gone.
/// A stream the host stopped (it took too long) means its counts must be fetched again.
async fn settled<H: UploadHost>(host: &H, send: SendStream) -> bool {
    match send.stopped().await {
        Ok(None) => true,
        Ok(Some(_)) => {
            host.uploads().stream_dropped();
            true
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn take(dir: &std::path::Path, data_bytes: usize) -> Uploads {
        std::fs::write(dir.join("track-01-a.wav"), vec![7u8; 128 + data_bytes]).unwrap();
        Uploads::default()
    }

    #[test]
    fn incomplete_refusal_fetches_the_hosts_counts_again() {
        let tmp = tempfile::tempdir().unwrap();
        let mut ups = take(tmp.path(), 1000);
        let t0 = Instant::now();
        ups.add("s", tmp.path().to_path_buf(), t0);
        ups.finish("s");
        ups.on_state("s", &[]);
        let refusal = Refusal::Incomplete { received: 128 };
        ups.on_refused("s", "track-01-a.wav", &refusal, t0);
        assert!(matches!(ups.next_action(t0), Action::Query(_)));
    }

    #[test]
    fn finish_info_is_hashed_once_per_file() {
        let tmp = tempfile::tempdir().unwrap();
        let mut ups = take(tmp.path(), 10);
        let t0 = Instant::now();
        ups.add("s", tmp.path().to_path_buf(), t0);
        ups.finish("s");
        ups.on_state("s", &[]);
        while matches!(ups.next_action(t0), Action::Chunk { .. }) {}
        let info = file_finish_info(tmp.path(), "track-01-a.wav").unwrap();
        ups.cache_finish("s", "track-01-a.wav", info.clone());
        ups.finish_failed("s", "track-01-a.wav", t0);
        let later = t0 + Duration::from_secs(5);
        match ups.next_action(later) {
            Action::Finish { cached, .. } => assert_eq!(cached, Some(info)),
            _ => panic!("expected a finish"),
        }
    }

    #[test]
    fn running_take_is_paced_at_twice_its_growth() {
        let tmp = tempfile::tempdir().unwrap();
        let mut ups = take(tmp.path(), 1_440_000);
        let t0 = Instant::now();
        ups.add("s", tmp.path().to_path_buf(), t0);
        ups.on_state("s", &[]);
        match ups.next_action(t0 + Duration::from_secs(10)) {
            Action::Chunk { pace, .. } => assert_eq!(pace, Some(288_000)),
            _ => panic!("expected a chunk"),
        }
        ups.finish("s");
        match ups.next_action(t0 + Duration::from_secs(10)) {
            Action::Chunk { pace, .. } => assert_eq!(pace, None, "finished takes go unpaced"),
            _ => panic!("expected a chunk"),
        }
    }

    #[test]
    fn restart_drops_the_cached_hash() {
        let tmp = tempfile::tempdir().unwrap();
        let mut ups = take(tmp.path(), 10);
        let t0 = Instant::now();
        ups.add("s", tmp.path().to_path_buf(), t0);
        ups.finish("s");
        ups.on_state("s", &[]);
        ups.cache_finish("s", "track-01-a.wav", (vec![0; 128], 1, [0; 32]));
        ups.on_restart("s", "track-01-a.wav");
        let mut action = ups.next_action(t0);
        while matches!(action, Action::Chunk { .. }) {
            action = ups.next_action(t0);
        }
        match action {
            Action::Finish { cached, .. } => assert_eq!(cached, None),
            _ => panic!("expected a finish"),
        }
    }

    fn video_take(dir: &std::path::Path) {
        std::fs::write(dir.join("track-01-a.wav"), vec![7u8; 1128]).unwrap();
        std::fs::write(dir.join("session.json"), br#"{"video":true}"#).unwrap();
        std::fs::write(dir.join("video-01-000.mov"), vec![1u8; 1000]).unwrap();
        std::fs::write(
            dir.join("video.json"),
            br#"{"state":"finished","segments":[{"file":"video-01-000.mov"}]}"#,
        )
        .unwrap();
    }

    /// Runs one upload to the point where only video is left, acking as the host would.
    fn audio_through(ups: &mut Uploads, s: &str, t: Instant) -> Vec<String> {
        let mut sent = Vec::new();
        for _ in 0..50 {
            match ups.next_action(t) {
                Action::Chunk { chunk, .. } => sent.push(chunk.file),
                Action::Finish { file, .. } => ups.on_state(
                    s,
                    &[FileState {
                        file,
                        received: 0,
                        done: true,
                    }],
                ),
                _ => {}
            }
        }
        sent
    }

    #[test]
    fn video_waits_until_no_take_records() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        video_take(a.path());
        std::fs::write(b.path().join("track-01-a.wav"), vec![7u8; 1128]).unwrap();
        let mut ups = Uploads::default();
        let t0 = Instant::now();
        ups.add("s1", a.path().to_path_buf(), t0);
        ups.finish("s1");
        ups.add("s2", b.path().to_path_buf(), t0);
        ups.on_state("s1", &[]);
        ups.on_state("s2", &[]);
        let sent = audio_through(&mut ups, "s1", t0);
        assert!(!sent.iter().any(|f| f.ends_with(".mov")), "{sent:?}");
        ups.finish("s2");
        let sent = audio_through(&mut ups, "s1", t0);
        assert!(sent.contains(&"video-01-000.mov".to_string()), "{sent:?}");
    }

    #[test]
    fn video_on_disk_does_not_raise_the_pace() {
        let tmp = tempfile::tempdir().unwrap();
        let mut ups = take(tmp.path(), 1_440_000);
        std::fs::write(tmp.path().join("video-01-000.mov"), vec![1u8; 50_000_000]).unwrap();
        let t0 = Instant::now();
        ups.add("s", tmp.path().to_path_buf(), t0);
        ups.on_state("s", &[]);
        match ups.next_action(t0 + Duration::from_secs(10)) {
            Action::Chunk { pace, .. } => assert_eq!(pace, Some(288_000)),
            _ => panic!("expected a chunk"),
        }
    }
}
