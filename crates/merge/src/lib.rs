//! Puts every track of a take on the host's timeline and writes the delivery package.
//!
//! Each Mac records with its own audio clock. The recorder logs when frames were
//! captured (anchors) and, on guests, how far the guest's clock is from the host's
//! (clock samples). Straight-line fits of both give each guest track's start offset
//! and drift on the host's timeline; guest tracks are resampled onto it.

pub mod align;
pub mod fcpxml;
pub mod fit;
pub mod layout;
pub mod loudness;
mod package;
pub mod program;
pub mod resample;
pub mod video;

pub use package::{MergeError, Options, Report, SourceReport, merge};
