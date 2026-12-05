//! Podcasto live room: a host's Mac runs the room, guests connect from the Podcasto app.
//!
//! The live connection is only for talking and for running the session; every device
//! records itself locally, so nothing here may ever stop a recording.

pub mod clock;
pub mod invite;
pub mod proto;
