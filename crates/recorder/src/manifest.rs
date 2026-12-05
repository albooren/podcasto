//! `session.json`: what was recorded, from which device, and how it ended.

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::RecorderError;
use crate::sink::Gap;
use crate::tracks::TrackSpec;

/// File name of the manifest inside a session directory.
pub const MANIFEST_FILE: &str = "session.json";
const MANIFEST_TMP: &str = "session.json.tmp";

/// Lifecycle of a session as last written to disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Recording,
    Finished,
    Failed,
}

/// A point on the session timeline that the host flagged (⌘M in the studio).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    /// Timeline frame (48 kHz) when it was added.
    pub at_frame: u64,
    pub label: String,
}

/// Set when this recording was made as a guest in a host's room: what the merge needs
/// to put it on the host's timeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteInfo {
    pub room_id: String,
    pub participant_id: u32,
    /// The host's clock when the host started recording.
    pub host_start_ns: u64,
    /// `host clock = this Mac's clock + offset`, from the lowest-RTT ping so far.
    pub clock_offset_ns: Option<i64>,
    pub clock_rtt_ns: Option<u64>,
}

/// Everything later stages (sync, merge) need to know about a local recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionManifest {
    pub format_version: u32,
    /// Episode title given in the studio, if any.
    #[serde(default)]
    pub title: Option<String>,
    pub device: String,
    pub sample_rate: u32,
    pub bit_depth: u16,
    pub tracks: Vec<TrackSpec>,
    /// Wall-clock start, informational only.
    pub started_at_unix_ms: u64,
    /// Monotonic host time of the first audio callback.
    pub first_callback_host_ns: Option<u64>,
    pub frames_written: u64,
    pub dropped_frames: u64,
    /// Where dropped frames were replaced by silence, in track frames.
    #[serde(default)]
    pub gaps: Vec<Gap>,
    /// Device-reported glitches (non-fatal).
    #[serde(default)]
    pub xruns: u64,
    #[serde(default)]
    pub markers: Vec<Marker>,
    #[serde(default)]
    pub remote: Option<RemoteInfo>,
    pub state: SessionState,
    pub stop_reason: Option<String>,
}

impl SessionManifest {
    /// Writes `session.json` via a synced temp file and rename, so a crash never leaves it half-written.
    pub fn write_atomic(&self, dir: &Path) -> Result<(), RecorderError> {
        let tmp = dir.join(MANIFEST_TMP);
        let mut file = File::create(&tmp)?;
        serde_json::to_writer_pretty(&mut file, self)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        fs::rename(&tmp, dir.join(MANIFEST_FILE))?;
        Ok(())
    }

    /// Reads `session.json` from a session directory.
    pub fn read(dir: &Path) -> Result<SessionManifest, RecorderError> {
        let bytes = fs::read(dir.join(MANIFEST_FILE))?;
        Ok(serde_json::from_slice(&bytes)?)
    }
}

#[cfg(test)]
pub(crate) mod tests_support {
    use super::*;
    use crate::tracks::tests::specs;

    /// A plausible two-track manifest in `state`, for tests.
    pub(crate) fn manifest_with(state: SessionState) -> SessionManifest {
        SessionManifest { state, ..sample() }
    }

    pub(crate) fn sample() -> SessionManifest {
        SessionManifest {
            format_version: 1,
            title: None,
            device: "Scarlett 8i6".to_string(),
            sample_rate: 48_000,
            bit_depth: 24,
            tracks: specs(&["sen", "deniz"]),
            started_at_unix_ms: 1_764_950_400_000,
            first_callback_host_ns: Some(123_456_789),
            frames_written: 48_000,
            dropped_frames: 0,
            gaps: Vec::new(),
            xruns: 0,
            markers: Vec::new(),
            remote: None,
            state: SessionState::Recording,
            stop_reason: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::tests_support::sample;
    use super::*;
    use crate::tracks::tests::temp_dir;

    #[test]
    fn round_trips_through_disk() {
        let dir = temp_dir();
        let m = sample();
        m.write_atomic(dir.path()).unwrap();
        assert_eq!(SessionManifest::read(dir.path()).unwrap(), m);
    }

    #[test]
    fn atomic_write_leaves_no_tmp() {
        let dir = temp_dir();
        sample().write_atomic(dir.path()).unwrap();
        assert!(dir.path().join(MANIFEST_FILE).exists());
        assert!(!dir.path().join("session.json.tmp").exists());
    }

    #[test]
    fn state_serializes_snake_case() {
        let json = serde_json::to_string(&sample()).unwrap();
        assert!(json.contains(r#""state":"recording""#), "{json}");
    }
}
