//! Moving a guest's finished and growing track files to the host, without a network:
//! the host's [`Inbox`] (checks, `.part` files, verification) and the guest's [`Outbox`]
//! (what to send next). `host.rs` and `guest.rs` carry these over QUIC.
//!
//! A WAV's first [`HEADER_ZONE`] bytes are rewritten by the recorder at every checkpoint,
//! so they travel only in the final step; everything after them is append-only until the
//! recorder's final trim, which the final length covers. `session.json` is rewritten as a
//! whole, so it is sent only once the take has ended.
//!
//! Video comes after the audio: closed segments (`video-NN-NNN.mov`, never rewritten)
//! once the take has ended and the guest allows it, then `video.json` once it says the
//! recording is over and every segment it lists is verified.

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
/// Files per guest per take (tracks, video segments and the two manifests).
pub const MAX_FILES: usize = 512;
/// One WAV: the recorder's 4 GiB limit plus room for the header.
pub const MAX_WAV_BYTES: u64 = (4 << 30) + (1 << 20);
pub const MAX_MANIFEST_BYTES: u64 = 1 << 20;
/// One closed video segment.
pub const MAX_VIDEO_SEGMENT_BYTES: u64 = 8 << 30;
pub const MANIFEST: &str = "session.json";
pub const VIDEO_MANIFEST: &str = "video.json";

const MAX_NAME_LEN: usize = 72;

/// `video-NN-NNN.mov`: camera number, segment number.
fn is_video_segment(name: &str) -> bool {
    let Some(rest) = name
        .strip_prefix("video-")
        .and_then(|r| r.strip_suffix(".mov"))
    else {
        return false;
    };
    let b = rest.as_bytes();
    b.len() == 6 && b[2] == b'-' && b[..2].iter().chain(&b[3..]).all(u8::is_ascii_digit)
}

/// A video file: a segment or `video.json`.
pub fn is_video(name: &str) -> bool {
    name == VIDEO_MANIFEST || is_video_segment(name)
}

/// `track-NN-<slug>.wav` (slug: lowercase ASCII letters, digits and `-`), `session.json`,
/// `video-NN-NNN.mov` or `video.json`.
pub fn valid_file_name(name: &str) -> bool {
    if name == MANIFEST || is_video(name) {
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
    if file == MANIFEST || is_video(file) {
        0
    } else {
        HEADER_ZONE
    }
}

fn max_bytes(file: &str) -> u64 {
    if file == MANIFEST || file == VIDEO_MANIFEST {
        MAX_MANIFEST_BYTES
    } else if is_video_segment(file) {
        MAX_VIDEO_SEGMENT_BYTES
    } else {
        MAX_WAV_BYTES
    }
}

/// What the transfer reads from `session.json`.
#[derive(Deserialize, Default)]
struct TakeManifest {
    #[serde(default)]
    tracks: Vec<TrackName>,
    #[serde(default)]
    video: bool,
}

#[derive(Deserialize)]
struct TrackName {
    file_name: String,
}

/// What the transfer reads from `video.json`.
#[derive(Deserialize)]
struct VideoManifest {
    #[serde(default)]
    state: String,
    #[serde(default)]
    segments: Vec<SegmentName>,
}

#[derive(Deserialize)]
struct SegmentName {
    file: String,
}

impl VideoManifest {
    /// The writer is done with it and the guest has settled what to keep: nothing more
    /// will be added or deleted. `withdrawing` waits for the guest's keep/delete answer.
    fn is_final(&self) -> bool {
        !self.state.is_empty() && self.state != "recording" && self.state != "withdrawing"
    }
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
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

    fn is_done(&self, file: &str) -> bool {
        self.files.get(file).is_some_and(|f| f.done)
    }

    fn manifest(&self) -> Option<TakeManifest> {
        if !self.is_done(MANIFEST) {
            return None;
        }
        read_json(&self.dir.join(MANIFEST))
    }

    /// The guest's audio is here in full: `session.json` verified, every track it lists
    /// (`tracks[].file_name`) verified, and no audio file still arriving.
    pub fn audio_complete(&self) -> bool {
        let Some(m) = self.manifest() else {
            return false;
        };
        self.files
            .values()
            .filter(|f| !is_video(&f.file))
            .all(|f| f.done)
            && m.tracks.iter().all(|t| self.is_done(&t.file_name))
    }

    /// The whole take is here: the audio, and when the manifest promised video,
    /// `video.json` and every segment it lists.
    pub fn complete(&self) -> bool {
        let Some(m) = self.manifest() else {
            return false;
        };
        if !self.audio_complete() || !self.all_done() {
            return false;
        }
        if !m.video {
            return true;
        }
        if !self.is_done(VIDEO_MANIFEST) {
            return false;
        }
        read_json::<VideoManifest>(&self.dir.join(VIDEO_MANIFEST))
            .is_some_and(|v| v.segments.iter().all(|s| self.is_done(&s.file)))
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
    allow_video: bool,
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
            allow_video: false,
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

    /// Video may move now (no take is recording on this Mac).
    pub fn set_allow_video(&mut self, allow: bool) {
        self.allow_video = allow;
    }

    /// Every file on disk with a transfer name (`session.json` once finished), sorted.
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

    fn video_manifest(&self) -> Option<VideoManifest> {
        read_json(&self.dir.join(VIDEO_MANIFEST))
    }

    fn take_manifest(&self) -> TakeManifest {
        read_json(&self.dir.join(MANIFEST)).unwrap_or_default()
    }

    /// Files to work on now, in order. Every track is verified by the host before
    /// `session.json` goes, so the host never sees a finished manifest before the tracks
    /// it names. Video segments follow the manifest (only when allowed, and only the ones a
    /// final `video.json` lists, so footage the guest may still delete never leaves), and
    /// `video.json` goes last, once every segment it lists is verified.
    fn sendable(&self) -> Vec<String> {
        let files = self.files();
        let (video, audio): (Vec<String>, Vec<String>) =
            files.into_iter().partition(|f| is_video(f));
        let tracks_done = audio
            .iter()
            .filter(|f| f.as_str() != MANIFEST)
            .all(|f| self.done.contains(f));
        let mut out: Vec<String> = audio
            .into_iter()
            .filter(|f| f != MANIFEST || tracks_done)
            .collect();
        if !(self.finished && self.allow_video && self.done.contains(MANIFEST)) {
            return out;
        }
        let Some(manifest) = self
            .video_manifest()
            .filter(|v| v.is_final() && video.iter().any(|f| f == VIDEO_MANIFEST))
        else {
            return out;
        };
        let listed: Vec<String> = video
            .into_iter()
            .filter(|f| f != VIDEO_MANIFEST && manifest.segments.iter().any(|s| &s.file == f))
            .collect();
        let ready = manifest
            .segments
            .iter()
            .all(|s| self.done.contains(&s.file));
        out.extend(listed);
        if ready {
            out.push(VIDEO_MANIFEST.to_string());
        }
        out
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

    /// Audio data bytes the host confirmed and on disk now (header zones excluded), for
    /// progress and pacing.
    pub fn progress(&self) -> (u64, u64) {
        self.progress_of(|f| !is_video(f))
    }

    /// The same for video files.
    pub fn video_progress(&self) -> (u64, u64) {
        self.progress_of(is_video)
    }

    fn progress_of(&self, pick: impl Fn(&str) -> bool) -> (u64, u64) {
        let files: Vec<String> = self.files().into_iter().filter(|f| pick(f)).collect();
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

    /// Finished, and every audio file and `session.json` verified by the host.
    pub fn audio_done(&self) -> bool {
        let files = self.files();
        self.finished
            && files.iter().any(|f| !is_video(f))
            && files
                .iter()
                .filter(|f| !is_video(f))
                .all(|f| self.done.contains(f))
    }

    /// The audio is done, and when `session.json` promised video, `video.json` and every
    /// segment are verified too.
    pub fn all_done(&self) -> bool {
        if !self.audio_done() {
            return false;
        }
        let files = self.files();
        if !files.iter().all(|f| self.done.contains(f)) {
            return false;
        }
        !self.take_manifest().video || self.done.contains(VIDEO_MANIFEST)
    }
}
