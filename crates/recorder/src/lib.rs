//! Local multi-track recording engine: every input channel to its own
//! crash-safe 48 kHz / 24-bit mono WAV.

pub mod clock;
pub mod convert;
pub mod cpal_source;
pub mod disk;
pub mod engine;
pub mod error;
pub mod manifest;
pub mod permission;
pub mod repair;
pub mod sessions;
pub mod sink;
pub mod source;
pub mod tracks;

pub use error::RecorderError;
