//! The host's side of transfers: where each take's guest files go, one inbox per guest
//! per take, and what to tell the guest and the app.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::host::HostEvent;
use crate::proto::ControlMsg;
use crate::transfer::{Inbox, Refusal};

const ACK_EVERY: Duration = Duration::from_millis(500);
const EVENT_EVERY: Duration = Duration::from_secs(1);
const REFUSAL_EVERY: Duration = Duration::from_millis(500);

/// Free bytes on the disk holding `path` (0 if unknown, which pauses uploads).
pub(crate) fn disk_free(path: &Path) -> u64 {
    recorder::disk::free_bytes(path).unwrap_or(0)
}

struct Entry {
    inbox: Inbox,
    session_id: String,
    pid: u32,
    last_ack: Option<Instant>,
    last_event: Option<Instant>,
    /// When the last refusal of each kind went out (one kind does not hide another).
    last_refusal: HashMap<std::mem::Discriminant<Refusal>, Instant>,
}

impl Entry {
    fn state_msg(&self) -> ControlMsg {
        ControlMsg::TransferState {
            session_id: self.session_id.clone(),
            files: self.inbox.state(),
        }
    }

    /// `done`, `audio_done` (audio verified, promised video still to come) or `receiving`.
    fn progress_state(&self) -> &'static str {
        if self.inbox.complete() {
            "done"
        } else if self.inbox.audio_complete() {
            "audio_done"
        } else {
            "receiving"
        }
    }

    fn event(&self, state: &str, message: Option<String>) -> HostEvent {
        let files = self.inbox.state();
        HostEvent::GuestTransfer {
            participant_id: self.pid,
            session_id: self.session_id.clone(),
            received_bytes: self.inbox.total_received(),
            files_done: files.iter().filter(|f| f.done).count() as u32,
            files_total: files.len() as u32,
            state: state.to_string(),
            message,
        }
    }
}

/// What to send back and report after a transfer step.
#[derive(Default)]
pub(crate) struct Reply {
    pub msgs: Vec<ControlMsg>,
    pub event: Option<HostEvent>,
}

type Entries = HashMap<(u32, String), Arc<Mutex<Entry>>>;

/// The admitted guest an upload comes from (taken from the connection, never the message).
#[derive(Clone, Copy)]
pub(crate) struct Uploader<'a> {
    pub pid: u32,
    pub name: &'a str,
}

pub(crate) struct HostUploads {
    sessions: Mutex<HashMap<String, PathBuf>>,
    entries: Mutex<Entries>,
    min_free: Mutex<u64>,
    free: fn(&Path) -> u64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// `NN name`, safe as one folder name.
fn guest_folder(pid: u32, name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':') {
                '-'
            } else {
                c
            }
        })
        .collect();
    let safe = safe.trim_start_matches('.').trim();
    if safe.is_empty() {
        format!("{pid:02} Konuk")
    } else {
        format!("{pid:02} {safe}")
    }
}

impl HostUploads {
    pub fn new(min_free: u64, free: fn(&Path) -> u64) -> HostUploads {
        HostUploads {
            sessions: Mutex::new(HashMap::new()),
            entries: Mutex::new(HashMap::new()),
            min_free: Mutex::new(min_free),
            free,
        }
    }

    pub fn set_min_free(&self, bytes: u64) {
        *lock(&self.min_free) = bytes;
    }

    /// Remembers where a take's guest files go (`None`: uploads for it are refused).
    pub fn set_session_dir(&self, session_id: &str, dir: Option<PathBuf>) {
        if let Some(dir) = dir {
            lock(&self.sessions).insert(session_id.to_string(), dir);
        }
    }

    /// Creates the folder for a guest in this take before any file arrives, so a guest
    /// who never sends anything still shows up (empty) for the merge. Best effort.
    pub fn expect(&self, pid: u32, name: &str, session_id: &str) {
        if let Some(dir) = lock(&self.sessions).get(session_id).cloned() {
            let _ = std::fs::create_dir_all(dir.join("konuklar").join(guest_folder(pid, name)));
        }
    }

    fn entry(&self, from: Uploader<'_>, session_id: &str) -> Result<Arc<Mutex<Entry>>, Refusal> {
        let (pid, name) = (from.pid, from.name);
        let Some(dir) = lock(&self.sessions).get(session_id).cloned() else {
            return Err(Refusal::UnknownSession);
        };
        let mut entries = lock(&self.entries);
        let min_free = *lock(&self.min_free);
        let e = entries
            .entry((pid, session_id.to_string()))
            .or_insert_with(|| {
                Arc::new(Mutex::new(Entry {
                    inbox: Inbox::new(
                        dir.join("konuklar").join(guest_folder(pid, name)),
                        min_free,
                        self.free,
                    ),
                    session_id: session_id.to_string(),
                    pid,
                    last_ack: None,
                    last_event: None,
                    last_refusal: HashMap::new(),
                }))
            });
        Ok(Arc::clone(e))
    }

    fn refused(
        &self,
        entry: Option<&mut Entry>,
        session_id: &str,
        file: &str,
        r: Refusal,
    ) -> Reply {
        let now = Instant::now();
        let mut reply = Reply::default();
        if let Some(e) = entry {
            let kind = std::mem::discriminant(&r);
            if e.last_refusal
                .get(&kind)
                .is_some_and(|t| now - *t < REFUSAL_EVERY)
            {
                return reply;
            }
            e.last_refusal.insert(kind, now);
            if matches!(r, Refusal::DiskFull) || !r.is_temporary() {
                reply.event = Some(e.event("refused", Some(r.message())));
            }
        }
        reply.msgs.push(ControlMsg::TransferRefused {
            session_id: session_id.to_string(),
            file: file.to_string(),
            refusal: r,
        });
        reply
    }

    /// Stores a chunk. Blocking (disk I/O): call off the async workers.
    pub fn chunk(
        &self,
        from: Uploader<'_>,
        session_id: &str,
        file: &str,
        offset: u64,
        bytes: &[u8],
    ) -> Reply {
        let entry = match self.entry(from, session_id) {
            Ok(e) => e,
            Err(r) => return self.refused(None, session_id, file, r),
        };
        let mut e = lock(&entry);
        let min_free = *lock(&self.min_free);
        e.inbox.set_min_free(min_free);
        match e.inbox.write(file, offset, bytes) {
            Ok(_) => {
                let now = Instant::now();
                let mut reply = Reply::default();
                if e.last_ack.is_none_or(|t| now - t >= ACK_EVERY) {
                    e.last_ack = Some(now);
                    reply.msgs.push(e.state_msg());
                }
                if e.last_event.is_none_or(|t| now - t >= EVENT_EVERY) {
                    e.last_event = Some(now);
                    reply.event = Some(e.event(e.progress_state(), None));
                }
                reply
            }
            Err(r) => self.refused(Some(&mut e), session_id, file, r),
        }
    }

    /// Final step of a file. Blocking (hashes the file): call off the async workers.
    pub fn finish(
        &self,
        from: Uploader<'_>,
        session_id: &str,
        file: &str,
        header_hex: &str,
        length: u64,
        sha_hex: &str,
    ) -> Reply {
        let entry = match self.entry(from, session_id) {
            Ok(e) => e,
            Err(r) => return self.refused(None, session_id, file, r),
        };
        let mut e = lock(&entry);
        let (Ok(header), Ok(sha)) = (hex::decode(header_hex), hex::decode(sha_hex)) else {
            return self.refused(Some(&mut e), session_id, file, Refusal::BadHeader);
        };
        let Ok(sha) = <[u8; 32]>::try_from(sha.as_slice()) else {
            return self.refused(Some(&mut e), session_id, file, Refusal::BadHeader);
        };
        match e.inbox.finish(file, &header, length, sha) {
            Ok(true) => {
                let mut reply = Reply {
                    msgs: vec![e.state_msg()],
                    event: None,
                };
                e.last_event = Some(Instant::now());
                reply.event = Some(e.event(e.progress_state(), None));
                reply
            }
            Ok(false) => Reply {
                msgs: vec![ControlMsg::TransferRestart {
                    session_id: session_id.to_string(),
                    file: file.to_string(),
                }],
                event: None,
            },
            Err(r) => {
                // Not throttled: the guest waits for this answer to retry.
                e.last_refusal.clear();
                self.refused(Some(&mut e), session_id, file, r)
            }
        }
    }

    /// The host's counts for a take, for a guest (re)starting its upload.
    pub fn query(&self, from: Uploader<'_>, session_id: &str) -> Reply {
        match self.entry(from, session_id) {
            Ok(entry) => Reply {
                msgs: vec![lock(&entry).state_msg()],
                event: None,
            },
            Err(r) => self.refused(None, session_id, "", r),
        }
    }
}
