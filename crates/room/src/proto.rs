//! Control messages (length-prefixed JSON on one stream) and audio datagram framing.

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Largest control frame accepted, in bytes.
pub const MAX_FRAME: usize = 64 * 1024;
/// Largest Opus payload carried in one datagram.
pub const MAX_AUDIO_PAYLOAD: usize = 1000;
const DATAGRAM_HEADER: usize = 8;

/// A participant as the room lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParticipantInfo {
    pub participant_id: u32,
    pub name: String,
    /// `waiting`, `admitted` or `disconnected`.
    pub state: String,
    pub muted: bool,
}

/// Everything sent on the control stream, in both directions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ControlMsg {
    /// Guest → host, first message. `participant_id` is set when reconnecting.
    Hello {
        room_id: String,
        token: String,
        participant_id: Option<u32>,
        /// The secret from `Welcome`, proving this is the same guest coming back.
        #[serde(default)]
        resume: Option<String>,
        name: String,
    },
    /// Host → guest: accepted on the connection level; `state` is `waiting` or `admitted`.
    Welcome {
        participant_id: u32,
        state: String,
        /// Per-guest secret to present when reconnecting.
        #[serde(default)]
        resume: String,
    },
    Rejected {
        reason: String,
    },
    Admitted,
    Removed,
    /// Host → guest: the host muted your live audio. Only the guest can unmute.
    Mute,
    /// Guest → host: the guest muted or unmuted themselves.
    SetMuted {
        muted: bool,
    },
    Participants {
        list: Vec<ParticipantInfo>,
    },
    StartRecording {
        session_id: String,
        title: String,
        host_start_ns: u64,
        /// Highest video quality for this take (`4k`, `1080p` or `off`); `None`: the
        /// host did not say (older host), guests decide alone.
        #[serde(default)]
        video_max: Option<String>,
    },
    StopRecording {
        session_id: String,
    },
    Marker {
        label: String,
    },
    /// Guest → host: what do you hold of this take? Answered with `TransferState`.
    TransferQuery {
        session_id: String,
    },
    /// Guest → host: a file is final. `header` (hex) is its header zone, `sha256` (hex)
    /// covers the whole file of `length` bytes.
    TransferFinish {
        session_id: String,
        file: String,
        header: String,
        length: u64,
        sha256: String,
    },
    /// Host → guest: how much of each file it holds.
    TransferState {
        session_id: String,
        files: Vec<crate::transfer::FileState>,
    },
    /// Host → guest: a chunk or final step was not taken.
    TransferRefused {
        session_id: String,
        file: String,
        refusal: crate::transfer::Refusal,
    },
    /// Host → guest: the hash did not match; send the file again from the start.
    TransferRestart {
        session_id: String,
        file: String,
    },
    /// Guest → host, about once a second while recording or right after it ends.
    RecordingStatus {
        session_id: String,
        elapsed_frames: u64,
        dropped_frames: u64,
        failure: Option<String>,
        /// `recording`, `finished` or `failed`.
        state: String,
        /// The guest app's video state, shown to the host as is.
        #[serde(default)]
        video: Option<String>,
    },
    Ping {
        id: u64,
        t0: u64,
    },
    Pong {
        id: u64,
        t0: u64,
        t1: u64,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("connection I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("control frame of {0} bytes is larger than {MAX_FRAME}")]
    TooLarge(usize),
    #[error("malformed control frame: {0}")]
    Malformed(#[from] serde_json::Error),
}

pub async fn write_frame<W: AsyncWrite + Unpin>(
    w: &mut W,
    msg: &ControlMsg,
) -> Result<(), FrameError> {
    let body = serde_json::to_vec(msg)?;
    if body.len() > MAX_FRAME {
        return Err(FrameError::TooLarge(body.len()));
    }
    w.write_all(&(body.len() as u32).to_be_bytes()).await?;
    w.write_all(&body).await?;
    w.flush().await?;
    Ok(())
}

pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> Result<ControlMsg, FrameError> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len).await?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(FrameError::TooLarge(len));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).await?;
    Ok(serde_json::from_slice(&body)?)
}

/// `[sender u32 BE][seq u32 BE][payload]`. Guests send with sender 0; the host fills it in.
pub fn encode_datagram(sender: u32, seq: u32, payload: &[u8]) -> bytes::Bytes {
    let mut out = Vec::with_capacity(DATAGRAM_HEADER + payload.len());
    out.extend_from_slice(&sender.to_be_bytes());
    out.extend_from_slice(&seq.to_be_bytes());
    out.extend_from_slice(payload);
    out.into()
}

pub fn decode_datagram(d: &[u8]) -> Option<(u32, u32, &[u8])> {
    if d.len() < DATAGRAM_HEADER {
        return None;
    }
    let sender = u32::from_be_bytes(d[0..4].try_into().ok()?);
    let seq = u32::from_be_bytes(d[4..8].try_into().ok()?);
    Some((sender, seq, &d[DATAGRAM_HEADER..]))
}

/// Precedes the bytes of one chunk on its own unidirectional stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkHeader {
    pub session_id: String,
    pub file: String,
    pub offset: u64,
    pub len: u32,
}

const MAX_CHUNK_HEADER: usize = 4096;

pub async fn write_chunk<W: AsyncWrite + Unpin>(
    w: &mut W,
    header: &ChunkHeader,
    bytes: &[u8],
) -> Result<(), FrameError> {
    let head = serde_json::to_vec(header)?;
    w.write_all(&(head.len() as u32).to_be_bytes()).await?;
    w.write_all(&head).await?;
    w.write_all(bytes).await?;
    Ok(())
}

/// Reads a chunk; refuses headers over 4 KiB and payloads over `MAX_CHUNK`.
pub async fn read_chunk<R: AsyncRead + Unpin>(
    r: &mut R,
) -> Result<(ChunkHeader, Vec<u8>), FrameError> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len).await?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_CHUNK_HEADER {
        return Err(FrameError::TooLarge(len));
    }
    let mut head = vec![0u8; len];
    r.read_exact(&mut head).await?;
    let header: ChunkHeader = serde_json::from_slice(&head)?;
    if header.len as usize > crate::transfer::MAX_CHUNK {
        return Err(FrameError::TooLarge(header.len as usize));
    }
    let mut bytes = vec![0u8; header.len as usize];
    r.read_exact(&mut bytes).await?;
    Ok((header, bytes))
}
