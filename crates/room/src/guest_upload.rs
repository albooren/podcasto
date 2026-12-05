//! The guest's side of transfers: one outbox per take, what to send next, and how the
//! host's answers move it along. Driven by an async loop in `guest.rs` while connected.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use quinn::Connection;
use tokio::sync::mpsc::UnboundedSender;

use crate::guest::GuestEvent;
use crate::proto::{self, ChunkHeader, ControlMsg};
use crate::transfer::{Chunk, FileState, Outbox, Refusal, file_finish_info};

/// Upload rate while the take is still running, so the live call keeps its bandwidth.
pub(crate) const PACED_BYTES_PER_SEC: u64 = 1 << 20;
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
    reported: Option<(u64, u64, bool, bool)>,
}

impl Upload {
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
        paced: bool,
    },
    Finish {
        session_id: String,
        dir: PathBuf,
        file: String,
    },
}

#[derive(Default)]
pub(crate) struct Uploads {
    list: Vec<Upload>,
    progress_at: Option<Instant>,
}

impl Uploads {
    pub fn add(&mut self, session_id: &str, dir: PathBuf) {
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
        }
    }

    pub fn on_refused(&mut self, session_id: &str, file: &str, refusal: &Refusal, now: Instant) {
        let Some(u) = self.get(session_id) else {
            return;
        };
        match refusal {
            Refusal::Incomplete { .. } => {
                u.outbox.finish_refused(file);
                u.finish_retry_at = Some(now + FINISH_RETRY);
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
            if let Some(chunk) = u.outbox.next_chunk() {
                return Action::Chunk {
                    session_id: u.session_id.clone(),
                    chunk,
                    paced: !u.outbox.is_finished(),
                };
            }
            if u.finish_retry_at.is_none_or(|t| now >= t)
                && let Some(file) = u.outbox.ready_to_finish().into_iter().next()
            {
                u.outbox.mark_finish_sent(&file);
                return Action::Finish {
                    session_id: u.session_id.clone(),
                    dir: u.outbox.dir().to_path_buf(),
                    file,
                };
            }
        }
        Action::Idle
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
            let now_state = (acked, total, done, failed);
            if u.reported == Some(now_state) {
                continue;
            }
            u.reported = Some(now_state);
            out.push(GuestEvent::TransferProgress {
                session_id: u.session_id.clone(),
                acked_bytes: acked,
                total_bytes: total,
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

/// Sends chunks and final steps for as long as this connection lasts.
pub(crate) async fn run<H: UploadHost>(
    host: Arc<H>,
    conn: Connection,
    tx: UnboundedSender<ControlMsg>,
) {
    host.uploads().reconnected();
    loop {
        let now = Instant::now();
        let action = host.uploads().next_action(now);
        for e in host.uploads().progress(now) {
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
                paced,
            } => {
                let header = ChunkHeader {
                    session_id,
                    file: chunk.file,
                    offset: chunk.offset,
                    len: chunk.bytes.len() as u32,
                };
                let Ok(mut send) = conn.open_uni().await else {
                    return;
                };
                if proto::write_chunk(&mut send, &header, &chunk.bytes)
                    .await
                    .is_err()
                    || send.finish().is_err()
                {
                    return;
                }
                if paced {
                    let secs = chunk.bytes.len() as f64 / PACED_BYTES_PER_SEC as f64;
                    tokio::time::sleep(Duration::from_secs_f64(secs)).await;
                }
            }
            Action::Finish {
                session_id,
                dir,
                file,
            } => {
                let f = file.clone();
                let info = tokio::task::spawn_blocking(move || file_finish_info(&dir, &f)).await;
                match info {
                    Ok(Ok((header, length, sha))) => {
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
                    _ => host
                        .uploads()
                        .finish_failed(&session_id, &file, Instant::now()),
                }
            }
        }
    }
}
