use std::path::PathBuf;

use thiserror::Error;

/// Errors produced by the recording engine.
#[derive(Debug, Error)]
pub enum RecorderError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("WAV error: {0}")]
    Wav(#[from] hound::Error),
    #[error("output directory {0} already exists and is not empty")]
    OutputDirNotEmpty(PathBuf),
    #[error("{labels} labels given for {channels} channels")]
    LabelCount { labels: usize, channels: usize },
    #[error("channel {channel} was chosen, but the input has {channels} channels")]
    NoSuchChannel { channel: u16, channels: u16 },
    #[error("no input device matches \"{query}\" (available: {})", available.join(", "))]
    DeviceNotFound {
        query: String,
        available: Vec<String>,
    },
    #[error("no default input device")]
    NoDefaultDevice,
    #[error("device \"{device}\" does not support {rate} Hz input (supported: {supported})")]
    UnsupportedRate {
        device: String,
        rate: u32,
        supported: String,
    },
    #[error(
        "microphone access is denied for this app; allow it in System Settings → Privacy & Security → Microphone (for the CLI: your terminal app)"
    )]
    MicAccessDenied,
    #[error(
        "{} is still being recorded; stop the recording before repairing",
        .0.display()
    )]
    SessionInProgress(PathBuf),
    #[error("no track-*.wav files in {}", .0.display())]
    NoTracks(PathBuf),
    #[error("no track could be repaired")]
    NothingRepairable,
    #[error("no marker with index {0}")]
    NoSuchMarker(usize),
    #[error("audio device error: {0}")]
    Audio(String),
    #[error("session manifest error: {0}")]
    Manifest(#[from] serde_json::Error),
    #[error("{path} is not a repairable WAV file: {reason}")]
    InvalidWav { path: PathBuf, reason: String },
}
