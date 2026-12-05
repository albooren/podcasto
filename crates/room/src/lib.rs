//! Podcasto live room: a host's Mac runs the room, guests connect from the Podcasto app.
//!
//! The live connection is only for talking and for running the session; every device
//! records itself locally, so nothing here may ever stop a recording.
//!
//! [`host::RoomHost`] and [`guest::RoomGuest`] own their own tokio runtime and expose a
//! synchronous API: call commands, drain events with `poll_events`, exchange Opus
//! packets with `send_audio` / `recv_audio`.

pub mod clock;
pub mod guest;
mod guest_upload;
pub mod host;
mod host_upload;
pub mod invite;
pub mod net;
pub mod proto;
pub mod tls;
pub mod transfer;

use std::collections::VecDeque;

#[derive(Debug, thiserror::Error)]
pub enum RoomError {
    #[error("network I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("TLS setup: {0}")]
    Tls(String),
}

/// Received audio packets kept for the app; the oldest go first when it falls behind.
const AUDIO_QUEUE: usize = 500;

pub(crate) fn push_audio(queue: &mut VecDeque<(u32, u32, Vec<u8>)>, packet: (u32, u32, Vec<u8>)) {
    if queue.len() == AUDIO_QUEUE {
        queue.pop_front();
    }
    queue.push_back(packet);
}

pub(crate) fn runtime() -> Result<tokio::runtime::Runtime, RoomError> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("podcasto-room")
        .enable_all()
        .build()?)
}

pub(crate) fn now_ns() -> u64 {
    recorder::clock::now_ns()
}
