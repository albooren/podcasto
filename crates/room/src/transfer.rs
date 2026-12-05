//! Moving a guest's finished and growing track files to the host, without a network:
//! the host's [`Inbox`] (checks, `.part` files, verification) and the guest's [`Outbox`]
//! (what to send next). `host.rs` and `guest.rs` carry these over QUIC.
//!
//! A WAV's first [`HEADER_ZONE`] bytes are rewritten by the recorder at every checkpoint,
//! so they travel only in the final step; everything after them is append-only until the
//! recorder's final trim, which the final length covers. `session.json` is rewritten as a
//! whole, so it is sent only once the take has ended.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Bytes at the start of a WAV that are sent only with the final length and hash.
pub const HEADER_ZONE: u64 = 128;
/// Largest chunk on the wire.
pub const MAX_CHUNK: usize = 1 << 20;
/// Files per guest per take.
pub const MAX_FILES: usize = 64;
/// One WAV: the recorder's 4 GiB limit plus room for the header.
pub const MAX_WAV_BYTES: u64 = (4 << 30) + (1 << 20);
pub const MAX_MANIFEST_BYTES: u64 = 1 << 20;
pub const MANIFEST: &str = "session.json";

const MAX_NAME_LEN: usize = 72;

/// `track-NN-<slug>.wav` (slug: lowercase ASCII letters, digits and `-`) or `session.json`.
pub fn valid_file_name(name: &str) -> bool {
    if name == MANIFEST {
        return true;
    }
    if name.len() > MAX_NAME_LEN {
        return false;
    }
    let Some(rest) = name
        .strip_prefix("track-")
        .and_then(|r| r.strip_suffix(".wav"))
    else {
        return false;
    };
    let (num, slug) = match rest.split_once('-') {
        Some(parts) => parts,
        None => return false,
    };
    num.len() == 2
        && num.bytes().all(|b| b.is_ascii_digit())
        && !slug.is_empty()
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn header_zone(file: &str) -> u64 {
    if file == MANIFEST { 0 } else { HEADER_ZONE }
}

fn max_bytes(file: &str) -> u64 {
    if file == MANIFEST {
        MAX_MANIFEST_BYTES
    } else {
        MAX_WAV_BYTES
    }
}

/// Why the host would not take a chunk or a final step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Refusal {
    BadName,
    TooManyFiles,
    TooLarge,
    /// Writing into the header zone outside the final step.
    BadOffset {
        zone: u64,
    },
    /// The chunk starts after what the host has; resend from `received`.
    Gap {
        received: u64,
    },
    /// Final step before all data arrived.
    Incomplete {
        received: u64,
    },
    /// The final header is not the header zone's size.
    BadHeader,
    /// Free space on the host is below the reserve; try again later.
    DiskFull,
    /// Only admitted guests may upload; try again once admitted.
    NotAdmitted,
    /// The host never started this take.
    UnknownSession,
    Io {
        message: String,
    },
}

impl Refusal {
    /// Turkish text for the host's guest list.
    pub fn message(&self) -> String {
        match self {
            Refusal::DiskFull => "Host'un diskinde yer kalmadı; aktarım bekliyor.".into(),
            Refusal::TooLarge | Refusal::TooManyFiles => "Dosya sınırı aşıldı.".into(),
            Refusal::UnknownSession => "Host bu kaydı başlatmamış.".into(),
            Refusal::NotAdmitted => "Konuk henüz kabul edilmedi.".into(),
            Refusal::Io { message } => format!("Yazılamadı: {message}"),
            _ => "Geçersiz aktarım verisi.".into(),
        }
    }
}

impl Refusal {
    /// Temporary: the guest waits and asks again. Otherwise it gives up on that take.
    pub fn is_temporary(&self) -> bool {
        matches!(
            self,
            Refusal::DiskFull
                | Refusal::NotAdmitted
                | Refusal::Gap { .. }
                | Refusal::Incomplete { .. }
                | Refusal::Io { .. }
        )
    }
}

impl From<io::Error> for Refusal {
    fn from(e: io::Error) -> Self {
        Refusal::Io {
            message: e.to_string(),
        }
    }
}

/// How much of a file the host holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileState {
    pub file: String,
    /// Bytes held from the start of the file, counting the header zone as held.
    pub received: u64,
    /// Verified and renamed to its final name.
    pub done: bool,
}

/// One guest's files for one take, on the host.
pub struct Inbox {
    dir: PathBuf,
    min_free: u64,
    free: fn(&Path) -> u64,
    files: BTreeMap<String, FileState>,
}

impl Inbox {
    /// `free` reports free bytes on the disk holding `dir`; writes are refused while it
    /// would drop below `min_free`.
    pub fn new(dir: PathBuf, min_free: u64, free: fn(&Path) -> u64) -> Inbox {
        Inbox {
            dir,
            min_free,
            free,
            files: BTreeMap::new(),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn set_min_free(&mut self, bytes: u64) {
        self.min_free = bytes;
    }

    fn part(&self, file: &str) -> PathBuf {
        self.dir.join(format!("{file}.part"))
    }

    fn entry(&mut self, file: &str) -> Result<&mut FileState, Refusal> {
        if !valid_file_name(file) {
            return Err(Refusal::BadName);
        }
        if !self.files.contains_key(file) && self.files.len() >= MAX_FILES {
            return Err(Refusal::TooManyFiles);
        }
        Ok(self
            .files
            .entry(file.to_string())
            .or_insert_with(|| FileState {
                file: file.to_string(),
                received: header_zone(file),
                done: false,
            }))
    }

    /// Stores `bytes` at `offset`; returns the bytes now held.
    pub fn write(&mut self, file: &str, offset: u64, bytes: &[u8]) -> Result<u64, Refusal> {
        let (free, min_free) = (self.free, self.min_free);
        let zone = header_zone(file);
        let state = self.entry(file)?.clone();
        if state.done {
            return Ok(state.received);
        }
        if offset < zone {
            return Err(Refusal::BadOffset { zone });
        }
        if offset > state.received {
            return Err(Refusal::Gap {
                received: state.received,
            });
        }
        let end = offset + bytes.len() as u64;
        if end > max_bytes(file) {
            return Err(Refusal::TooLarge);
        }
        if end <= state.received {
            return Ok(state.received);
        }
        let new = &bytes[(state.received - offset) as usize..];
        if free(&self.dir) < min_free.saturating_add(new.len() as u64) {
            return Err(Refusal::DiskFull);
        }
        fs::create_dir_all(&self.dir)?;
        let mut f = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.part(file))?;
        f.seek(SeekFrom::Start(state.received))?;
        f.write_all(new)?;
        let entry = self.entry(file)?;
        entry.received = end;
        Ok(end)
    }

    /// Writes the header, trims to `length` and checks the hash. `Ok(true)`: verified and
    /// renamed. `Ok(false)`: the hash did not match; the file starts over.
    pub fn finish(
        &mut self,
        file: &str,
        header: &[u8],
        length: u64,
        sha256: [u8; 32],
    ) -> Result<bool, Refusal> {
        let zone = header_zone(file);
        let state = self.entry(file)?.clone();
        if state.done {
            return Ok(true);
        }
        if header.len() as u64 != zone.min(length) {
            return Err(Refusal::BadHeader);
        }
        if length > max_bytes(file) {
            return Err(Refusal::TooLarge);
        }
        if length > state.received {
            return Err(Refusal::Incomplete {
                received: state.received,
            });
        }
        fs::create_dir_all(&self.dir)?;
        let part = self.part(file);
        let mut f = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&part)?;
        f.seek(SeekFrom::Start(0))?;
        f.write_all(header)?;
        f.set_len(length)?;
        f.sync_all()?;
        f.seek(SeekFrom::Start(0))?;
        if sha256_of(&mut f)? == sha256 {
            fs::rename(&part, self.dir.join(file))?;
            let entry = self.entry(file)?;
            entry.received = length;
            entry.done = true;
            Ok(true)
        } else {
            f.set_len(0)?;
            self.entry(file)?.received = zone;
            Ok(false)
        }
    }

    pub fn state(&self) -> Vec<FileState> {
        self.files.values().cloned().collect()
    }

    /// Data bytes held, not counting header zones.
    pub fn total_received(&self) -> u64 {
        self.files
            .values()
            .map(|f| f.received.saturating_sub(header_zone(&f.file)))
            .sum()
    }

    pub fn all_done(&self) -> bool {
        !self.files.is_empty() && self.files.values().all(|f| f.done)
    }

    /// The guest's take is here in full: `session.json` verified, and every track it
    /// lists (`tracks[].file_name`) verified too.
    pub fn complete(&self) -> bool {
        if !self.files.get(MANIFEST).is_some_and(|f| f.done) {
            return false;
        }
        #[derive(Deserialize)]
        struct Track {
            file_name: String,
        }
        #[derive(Deserialize)]
        struct Manifest {
            #[serde(default)]
            tracks: Vec<Track>,
        }
        let Ok(text) = fs::read(self.dir.join(MANIFEST)) else {
            return false;
        };
        let Ok(manifest) = serde_json::from_slice::<Manifest>(&text) else {
            return false;
        };
        self.all_done()
            && manifest
                .tracks
                .iter()
                .all(|t| self.files.get(&t.file_name).is_some_and(|f| f.done))
    }
}

fn sha256_of(r: &mut impl Read) -> io::Result<[u8; 32]> {
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().into())
}

/// Header zone bytes, final length and SHA-256 of `dir/file` (blocking: hashes it all).
pub fn file_finish_info(dir: &Path, file: &str) -> io::Result<(Vec<u8>, u64, [u8; 32])> {
    let mut f = File::open(dir.join(file))?;
    let len = f.metadata()?.len();
    let mut header = vec![0u8; header_zone(file).min(len) as usize];
    f.read_exact(&mut header)?;
    f.seek(SeekFrom::Start(0))?;
    Ok((header, len, sha256_of(&mut f)?))
}

/// A piece of a file to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub file: String,
    pub offset: u64,
    pub bytes: Vec<u8>,
}

/// One take's folder on the guest: what has been sent and what the host confirmed.
/// Reads files only; never writes or locks them.
pub struct Outbox {
    dir: PathBuf,
    finished: bool,
    sent: HashMap<String, u64>,
    acked: HashMap<String, u64>,
    done: HashSet<String>,
    finish_sent: HashSet<String>,
}

impl Outbox {
    pub fn new(dir: PathBuf) -> Outbox {
        Outbox {
            dir,
            finished: false,
            sent: HashMap::new(),
            acked: HashMap::new(),
            done: HashSet::new(),
            finish_sent: HashSet::new(),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The take has ended: files are final and `session.json` may go.
    pub fn set_finished(&mut self) {
        self.finished = true;
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Track files, plus `session.json` once finished, sorted.
    pub fn files(&self) -> Vec<String> {
        let mut out: Vec<String> = fs::read_dir(&self.dir)
            .map(|rd| {
                rd.filter_map(|e| e.ok()?.file_name().into_string().ok())
                    .filter(|n| valid_file_name(n) && (n != MANIFEST || self.finished))
                    .collect()
            })
            .unwrap_or_default();
        out.sort();
        out
    }

    fn len_of(&self, file: &str) -> Option<u64> {
        fs::metadata(self.dir.join(file)).ok().map(|m| m.len())
    }

    /// The next bytes the host does not have yet, if any.
    /// Every track file is verified by the host; only then does `session.json` go, so
    /// the host never sees a finished manifest before the tracks it names.
    fn tracks_done(&self, files: &[String]) -> bool {
        files
            .iter()
            .filter(|f| f.as_str() != MANIFEST)
            .all(|f| self.done.contains(f))
    }

    /// Files to work on now: the tracks, and the manifest once they are all verified.
    fn sendable(&self) -> Vec<String> {
        let files = self.files();
        let tracks_done = self.tracks_done(&files);
        files
            .into_iter()
            .filter(|f| f != MANIFEST || tracks_done)
            .collect()
    }

    pub fn next_chunk(&mut self) -> Option<Chunk> {
        for file in self.sendable() {
            if self.done.contains(&file) {
                continue;
            }
            let zone = header_zone(&file);
            let pos = self.sent.get(&file).copied().unwrap_or(zone);
            let Some(len) = self.len_of(&file) else {
                continue;
            };
            if pos >= len {
                continue;
            }
            let n = (len - pos).min(MAX_CHUNK as u64) as usize;
            let mut bytes = vec![0u8; n];
            let read = File::open(self.dir.join(&file)).and_then(|mut f| {
                f.seek(SeekFrom::Start(pos))?;
                f.read_exact(&mut bytes)
            });
            if read.is_err() {
                continue;
            }
            self.sent.insert(file.clone(), pos + n as u64);
            return Some(Chunk {
                file,
                offset: pos,
                bytes,
            });
        }
        None
    }

    /// Files whose data has all been sent and whose final step is due (take finished).
    pub fn ready_to_finish(&self) -> Vec<String> {
        if !self.finished {
            return Vec::new();
        }
        self.sendable()
            .into_iter()
            .filter(|f| !self.done.contains(f) && !self.finish_sent.contains(f))
            .filter(|f| {
                let zone = header_zone(f);
                let sent = self.sent.get(f).copied().unwrap_or(zone);
                self.len_of(f).is_some_and(|len| sent >= len)
            })
            .collect()
    }

    /// Header zone bytes, final length and SHA-256 of a finished file.
    pub fn finish_info(&self, file: &str) -> io::Result<(Vec<u8>, u64, [u8; 32])> {
        file_finish_info(&self.dir, file)
    }

    pub fn mark_finish_sent(&mut self, file: &str) {
        self.finish_sent.insert(file.to_string());
    }

    /// Records the host's confirmations while connected. Data still in flight is not
    /// resent.
    pub fn ack(&mut self, host: &[FileState]) {
        for f in host {
            self.acked.insert(f.file.clone(), f.received);
            if f.done {
                self.done.insert(f.file.clone());
                self.finish_sent.remove(&f.file);
            }
        }
    }

    /// After a reconnect: the host's counts are all it has. Files it does not list start
    /// from the beginning; final steps go again.
    pub fn resync(&mut self, host: &[FileState]) {
        self.sent.clear();
        self.finish_sent.clear();
        self.acked.clear();
        self.ack(host);
        for f in host {
            if !f.done {
                self.sent.insert(f.file.clone(), f.received);
            }
        }
    }

    /// The host's hash check failed: send the whole file again.
    pub fn restart(&mut self, file: &str) {
        self.sent.remove(file);
        self.acked.remove(file);
        self.finish_sent.remove(file);
        self.done.remove(file);
    }

    /// The host refused the final step for now (data still arriving): try again later.
    pub fn finish_refused(&mut self, file: &str) {
        self.finish_sent.remove(file);
    }

    /// Bytes the host confirmed, per file.
    pub fn acked(&self) -> HashMap<String, u64> {
        self.acked.clone()
    }

    /// Data bytes the host confirmed and the data bytes on disk now (header zones
    /// excluded), for progress.
    pub fn progress(&self) -> (u64, u64) {
        let files = self.files();
        let total = files
            .iter()
            .map(|f| self.len_of(f).unwrap_or(0).saturating_sub(header_zone(f)))
            .sum();
        let acked = files
            .iter()
            .map(|f| {
                if self.done.contains(f) {
                    self.len_of(f).unwrap_or(0).saturating_sub(header_zone(f))
                } else {
                    self.acked
                        .get(f)
                        .copied()
                        .unwrap_or(0)
                        .saturating_sub(header_zone(f))
                }
            })
            .sum();
        (acked, total)
    }

    /// Finished and every file verified by the host.
    pub fn all_done(&self) -> bool {
        let files = self.files();
        self.finished && !files.is_empty() && files.iter().all(|f| self.done.contains(f))
    }
}
