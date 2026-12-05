use thiserror::Error;

/// Errors produced by the recording engine.
#[derive(Debug, Error)]
pub enum RecorderError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
