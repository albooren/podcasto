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
    #[error("session manifest error: {0}")]
    Manifest(#[from] serde_json::Error),
    #[error("{path} is not a repairable WAV file: {reason}")]
    InvalidWav { path: PathBuf, reason: String },
}
