//! Rewrites WAV headers after an unclean shutdown so every whole frame on disk is readable.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::RecorderError;
use crate::manifest::{MANIFEST_FILE, SessionManifest, SessionState};

/// What [`repair_wav`] found and did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepairReport {
    pub file: PathBuf,
    /// Frames the header claimed before repair.
    pub header_frames: u64,
    /// Whole frames on disk, now described by the header.
    pub recovered_frames: u64,
    /// Whether the file was modified.
    pub changed: bool,
}

struct Layout {
    riff_size: u32,
    block_align: u64,
    data_start: u64,
    data_size: u32,
}

fn invalid(path: &Path, reason: &str) -> RecorderError {
    RecorderError::InvalidWav {
        path: path.to_path_buf(),
        reason: reason.to_string(),
    }
}

fn read_u32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// Takes the advisory lock a recording holds on its tracks; fails if a recorder has it.
pub(crate) fn lock_exclusive(file: &File, path: &Path) -> Result<(), RecorderError> {
    match file.try_lock() {
        Ok(()) => Ok(()),
        Err(std::fs::TryLockError::WouldBlock) => {
            Err(RecorderError::SessionInProgress(path.to_path_buf()))
        }
        Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

/// True if well-formed chunks start at `pos` and end exactly at the end of the file.
fn chunks_reach_end(file: &mut File, mut pos: u64, len: u64) -> Result<bool, RecorderError> {
    while pos + 8 <= len {
        let mut header = [0u8; 8];
        file.seek(SeekFrom::Start(pos))?;
        file.read_exact(&mut header)?;
        if !header[..4]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b' ')
        {
            return Ok(false);
        }
        let size = u64::from(read_u32(&header[4..8]));
        pos += 8 + size + (size & 1);
    }
    Ok(pos == len)
}

/// Cuts the file at `end` and makes the RIFF and data sizes describe `data_bytes` of audio.
fn rewrite_sizes(
    file: &mut File,
    path: &Path,
    layout: &Layout,
    data_bytes: u64,
) -> Result<(), RecorderError> {
    let data_size =
        u32::try_from(data_bytes).map_err(|_| invalid(path, "data exceeds the 4 GiB WAV limit"))?;
    let end = layout.data_start + data_bytes;
    let riff_size = u32::try_from(end - 8).map_err(|_| invalid(path, "file exceeds 4 GiB"))?;
    file.set_len(end)?;
    file.seek(SeekFrom::Start(4))?;
    file.write_all(&riff_size.to_le_bytes())?;
    file.seek(SeekFrom::Start(layout.data_start - 4))?;
    file.write_all(&data_size.to_le_bytes())?;
    file.sync_all()?;
    Ok(())
}

fn read_layout(file: &mut File, path: &Path, len: u64) -> Result<Layout, RecorderError> {
    let mut head = [0u8; 12];
    file.read_exact(&mut head)
        .map_err(|_| invalid(path, "file is shorter than a RIFF header"))?;
    if &head[0..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        return Err(invalid(path, "missing RIFF/WAVE signature"));
    }
    let riff_size = read_u32(&head[4..8]);
    let mut pos = 12u64;
    let mut block_align = None;
    while pos + 8 <= len {
        let mut chunk = [0u8; 8];
        file.seek(SeekFrom::Start(pos))?;
        file.read_exact(&mut chunk)?;
        let size = read_u32(&chunk[4..8]);
        match &chunk[0..4] {
            b"fmt " => {
                if size < 16 {
                    return Err(invalid(path, "fmt chunk too short"));
                }
                let mut fmt = [0u8; 16];
                file.read_exact(&mut fmt)?;
                block_align = Some(u64::from(u16::from_le_bytes([fmt[12], fmt[13]])));
            }
            b"data" => {
                let block_align = block_align
                    .filter(|&b| b > 0)
                    .ok_or_else(|| invalid(path, "no valid fmt chunk before data"))?;
                return Ok(Layout {
                    riff_size,
                    block_align,
                    data_start: pos + 8,
                    data_size: size,
                });
            }
            _ => {}
        }
        pos += 8 + u64::from(size) + u64::from(size & 1);
    }
    Err(invalid(path, "no data chunk"))
}

/// Makes the header describe every whole frame on disk; drops a partial trailing frame.
/// A file whose data chunk is followed by well-formed chunks (written by another tool)
/// is consistent and left alone. Refuses a track that a running recording holds.
pub fn repair_wav(path: &Path) -> Result<RepairReport, RecorderError> {
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    lock_exclusive(&file, path)?;
    let len = file.metadata()?.len();
    let layout = read_layout(&mut file, path, len)?;
    let header_frames = u64::from(layout.data_size) / layout.block_align;

    let declared_size = u64::from(layout.data_size);
    let declared_end = layout.data_start + declared_size + (declared_size & 1);
    if declared_size > 0 && declared_end < len && chunks_reach_end(&mut file, declared_end, len)? {
        return Ok(RepairReport {
            file: path.to_path_buf(),
            header_frames,
            recovered_frames: header_frames,
            changed: false,
        });
    }

    let available = len.saturating_sub(layout.data_start);
    let frames = available / layout.block_align;
    let data_bytes = frames * layout.block_align;
    let data_size =
        u32::try_from(data_bytes).map_err(|_| invalid(path, "data exceeds the 4 GiB WAV limit"))?;
    let end = layout.data_start + data_bytes;
    let riff_size = u32::try_from(end - 8).map_err(|_| invalid(path, "file exceeds 4 GiB"))?;

    let changed = layout.data_size != data_size || layout.riff_size != riff_size || len != end;
    if changed {
        rewrite_sizes(&mut file, path, &layout, data_bytes)?;
    }
    Ok(RepairReport {
        file: path.to_path_buf(),
        header_frames,
        recovered_frames: frames,
        changed,
    })
}

/// Shortens a consistent track (audio is its last chunk) to `frames` frames, so tracks of
/// one session end together. Returns false if it already has `frames` frames or fewer.
pub fn trim_wav(path: &Path, frames: u64) -> Result<bool, RecorderError> {
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    lock_exclusive(&file, path)?;
    let len = file.metadata()?.len();
    let layout = read_layout(&mut file, path, len)?;
    let data_size = u64::from(layout.data_size);
    if layout.data_start + data_size + (data_size & 1) != len {
        return Err(invalid(
            path,
            "audio is not the last chunk; repair the file first",
        ));
    }
    if frames >= data_size / layout.block_align {
        return Ok(false);
    }
    rewrite_sizes(&mut file, path, &layout, frames * layout.block_align)?;
    Ok(true)
}

/// `session.json` stop reason after recovering a killed recording.
pub const RECOVERED_REASON: &str = "recovered after unclean shutdown";

/// What happened to one track during [`repair_session`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrackOutcome {
    pub file: PathBuf,
    pub header_frames: u64,
    pub recovered_frames: u64,
    /// The header was rewritten.
    pub changed: bool,
    /// Shortened to this many frames so all tracks end together.
    pub trimmed_to: Option<u64>,
    /// The track could not be read; it was left as it was.
    pub error: Option<String>,
}

/// Result of [`repair_session`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionRepair {
    pub tracks: Vec<TrackOutcome>,
    /// Frames in every repaired track.
    pub frames: u64,
    /// The new `session.json` state, if it was changed.
    pub state: Option<SessionState>,
    /// Tracks that could not be repaired.
    pub failures: usize,
}

/// `track-*.wav` files in `dir`, sorted.
pub fn session_track_files(dir: &Path) -> Result<Vec<PathBuf>, RecorderError> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("track-") && n.ends_with(".wav"))
        })
        .collect();
    files.sort();
    Ok(files)
}

/// Repairs every readable track of a session, trims them to a common length and fixes a
/// `session.json` left in state `recording`: `failed` if a header needed repair (the
/// recorder was killed), `finished` if the tracks were complete. Refuses a live session.
pub fn repair_session(dir: &Path) -> Result<SessionRepair, RecorderError> {
    let files = session_track_files(dir)?;
    if files.is_empty() {
        return Err(RecorderError::NoTracks(dir.to_path_buf()));
    }
    let mut tracks = Vec::with_capacity(files.len());
    for file in files {
        match repair_wav(&file) {
            Ok(r) => tracks.push(TrackOutcome {
                file,
                header_frames: r.header_frames,
                recovered_frames: r.recovered_frames,
                changed: r.changed,
                trimmed_to: None,
                error: None,
            }),
            Err(e @ RecorderError::SessionInProgress(_)) => return Err(e),
            Err(e) => tracks.push(TrackOutcome {
                file,
                header_frames: 0,
                recovered_frames: 0,
                changed: false,
                trimmed_to: None,
                error: Some(e.to_string()),
            }),
        }
    }
    let failures = tracks.iter().filter(|t| t.error.is_some()).count();
    let frames = tracks
        .iter()
        .filter(|t| t.error.is_none())
        .map(|t| t.recovered_frames)
        .min()
        .ok_or(RecorderError::NothingRepairable)?;
    for track in tracks.iter_mut().filter(|t| t.error.is_none()) {
        if trim_wav(&track.file, frames)? {
            track.trimmed_to = Some(frames);
        }
    }
    let any_changed = tracks.iter().any(|t| t.changed || t.trimmed_to.is_some());
    let mut state = None;
    if dir.join(MANIFEST_FILE).exists() {
        let mut manifest = SessionManifest::read(dir)?;
        if manifest.state == SessionState::Recording {
            manifest.frames_written = frames;
            if any_changed {
                manifest.state = SessionState::Failed;
                manifest.stop_reason = Some(RECOVERED_REASON.to_string());
            } else {
                manifest.state = SessionState::Finished;
                manifest.stop_reason = None;
            }
            manifest.write_atomic(dir)?;
            state = Some(manifest.state);
        }
    }
    Ok(SessionRepair {
        tracks,
        frames,
        state,
        failures,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tracks::TrackSet;
    use crate::tracks::tests::{specs, temp_dir};
    use std::io::Write;

    fn i24_bytes(frames: usize, value: i32) -> Vec<u8> {
        let b = value.to_le_bytes();
        (0..frames).flat_map(|_| [b[0], b[1], b[2]]).collect()
    }

    /// Header written at 4800 frames, then 2400 more frames reach the file without a header
    /// update — the state a SIGKILL leaves between two checkpoints.
    fn stale_header_file() -> (tempfile::TempDir, PathBuf) {
        let dir = temp_dir();
        let specs = specs(&["a"]);
        let mut set = TrackSet::create(dir.path(), &specs).unwrap();
        set.write_interleaved(&vec![0.5; 4800]).unwrap();
        set.finalize().unwrap();
        let path = dir.path().join(&specs[0].file_name);
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        f.write_all(&i24_bytes(2400, 1000)).unwrap();
        (dir, path)
    }

    #[test]
    fn repair_recovers_data_written_after_last_flush() {
        let (_dir, path) = stale_header_file();
        let report = repair_wav(&path).unwrap();
        assert_eq!(report.header_frames, 4800);
        assert_eq!(report.recovered_frames, 7200);
        assert!(report.changed);
        let r = hound::WavReader::open(&path).unwrap();
        assert_eq!(r.len(), 7200);
    }

    #[test]
    fn repair_is_noop_on_clean_file() {
        let dir = temp_dir();
        let specs = specs(&["a"]);
        let mut set = TrackSet::create(dir.path(), &specs).unwrap();
        set.write_interleaved(&vec![0.1; 480]).unwrap();
        set.finalize().unwrap();
        let report = repair_wav(&dir.path().join(&specs[0].file_name)).unwrap();
        assert!(!report.changed);
        assert_eq!(report.recovered_frames, 480);
    }

    #[test]
    fn repair_drops_partial_trailing_frame() {
        let (_dir, path) = stale_header_file();
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        f.write_all(&[1, 2]).unwrap();
        drop(f);
        let report = repair_wav(&path).unwrap();
        assert_eq!(report.recovered_frames, 7200);
        let r = hound::WavReader::open(&path).unwrap();
        assert_eq!(r.len(), 7200);
        assert_eq!(r.into_samples::<i32>().last().unwrap().unwrap(), 1000);
    }

    #[test]
    fn repair_refuses_track_being_recorded() {
        let dir = temp_dir();
        let specs = specs(&["a"]);
        let mut set = TrackSet::create(dir.path(), &specs).unwrap();
        set.write_interleaved(&vec![0.5; 480]).unwrap();
        set.flush().unwrap();
        let path = dir.path().join(&specs[0].file_name);
        let before = std::fs::read(&path).unwrap();
        let err = repair_wav(&path).unwrap_err();
        assert!(matches!(err, RecorderError::SessionInProgress(_)), "{err}");
        assert_eq!(std::fs::read(&path).unwrap(), before);
        set.finalize().unwrap();
    }

    #[test]
    fn repair_leaves_trailing_chunks_alone() {
        let dir = temp_dir();
        let specs = specs(&["a"]);
        let mut set = TrackSet::create(dir.path(), &specs).unwrap();
        set.write_interleaved(&vec![0.5; 480]).unwrap();
        set.finalize().unwrap();
        let path = dir.path().join(&specs[0].file_name);
        // A foreign tool appended a metadata chunk after the audio and updated the RIFF size.
        let mut bytes = std::fs::read(&path).unwrap();
        bytes.extend_from_slice(b"LIST\x0a\x00\x00\x00INFOISFTab");
        let riff = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&riff.to_le_bytes());
        std::fs::write(&path, &bytes).unwrap();

        let report = repair_wav(&path).unwrap();
        assert!(!report.changed);
        assert_eq!(report.recovered_frames, 480);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn trim_wav_cuts_to_frame_count() {
        let (_dir, path) = stale_header_file();
        repair_wav(&path).unwrap();
        assert!(trim_wav(&path, 5000).unwrap());
        let r = hound::WavReader::open(&path).unwrap();
        assert_eq!(r.len(), 5000);
        assert!(!trim_wav(&path, 6000).unwrap());
        assert_eq!(hound::WavReader::open(&path).unwrap().len(), 5000);
    }

    #[test]
    fn repair_rejects_non_wav() {
        let dir = temp_dir();
        let path = dir.path().join("x.wav");
        std::fs::write(&path, b"not a wav file at all").unwrap();
        assert!(repair_wav(&path).is_err());
    }
}
