//! Wire protocol, handshake capability negotiation, input/control events,
//! video frame headers, and compact connection tickets for `neardesk`.

pub mod control;
pub mod framing;
pub mod handshake;
pub mod ticket;
pub mod video;

pub use control::{
    ControlMessage, InputEvent, KeyframeReason, MAX_ACCESS_PASSWORD_BYTES, MouseButton,
    PhysicalKey, is_valid_wire_access_password,
};
pub use framing::{
    decode_control_message, decode_video_frame, encode_control_message, encode_video_frame,
};
pub use handshake::{
    Capabilities, ColorSpace, HandshakeRequest, HandshakeResponse, HostOs, NegotiatedSession,
    negotiate_session,
};
pub use ticket::{ConnectionTicket, TICKET_PREFIX};
pub use video::{CodecKind, PixelFormat, VideoFrameHeader};

/// Current wire protocol version.
pub const PROTOCOL_VERSION: u16 = 3;

/// ALPN identifier negotiated over iroh QUIC/TLS 1.3.
/// Keep the wire value stable for existing M3 peers.
pub const NEARDESK_ALPN: &[u8] = b"remote-assist/m3/3-stream";

/// Upper bound for a single framed control message (1 MiB).
pub const MAX_CONTROL_MESSAGE_BYTES: usize = 1024 * 1024;

/// Upper bound for a single encoded video frame payload (32 MiB).
pub const MAX_VIDEO_FRAME_BYTES: usize = 32 * 1024 * 1024;

/// Protocol-level errors.
#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("serialization failed: {0}")]
    Serialize(String),

    #[error("deserialization failed: {0}")]
    Deserialize(String),

    #[error("invalid ticket format: {0}")]
    InvalidTicket(String),

    #[error("unsupported protocol version: remote={remote}, local={local}")]
    VersionMismatch { remote: u16, local: u16 },

    #[error("capability negotiation failed: {0}")]
    IncompatibleCapabilities(String),

    #[error("frame or message exceeds maximum size ({size} > {max})")]
    MessageTooLarge { size: usize, max: usize },

    #[error("truncated frame or message: expected {expected} bytes, got {actual}")]
    Truncated { expected: usize, actual: usize },
}
