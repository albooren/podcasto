//! Local multi-track recording engine: every input channel to its own
//! crash-safe 48 kHz / 24-bit mono WAV.

pub mod clock;
pub mod convert;
pub mod error;
pub mod sink;

pub use error::RecorderError;
