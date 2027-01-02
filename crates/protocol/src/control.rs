use serde::{Deserialize, Serialize};

use crate::{HandshakeRequest, HandshakeResponse};

/// Mouse button identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

/// Platform-independent physical keys for low-latency keyboard control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PhysicalKey {
    // Letters
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    // Digits
    Digit0,
    Digit1,
    Digit2,
    Digit3,
    Digit4,
    Digit5,
    Digit6,
    Digit7,
    Digit8,
    Digit9,
    // Function keys
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    // Navigation & Editing
    Escape,
    Tab,
    Space,
    Enter,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    // Punctuation
    Minus,
    Equal,
    BracketLeft,
    BracketRight,
    Backslash,
    Semicolon,
    Quote,
    Backquote,
    Comma,
    Period,
    Slash,
    // Modifiers
    ControlLeft,
    ControlRight,
    ShiftLeft,
    ShiftRight,
    AltLeft,
    AltRight,
    MetaLeft,
    MetaRight,
    CapsLock,
}

/// Input events sent from the controller (client) to the controlled host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum InputEvent {
    /// Absolute mouse move in normalized `[0.0, 1.0]` coordinates relative to the target display.
    MouseMove { x: f32, y: f32, display_id: u32 },
    /// Mouse button press or release.
    MouseButton { button: MouseButton, pressed: bool },
    /// Mouse wheel delta (positive `delta_y` scrolls up, positive `delta_x` scrolls right).
    MouseWheel { delta_x: f32, delta_y: f32 },
    /// Physical key press or release.
    Key { code: PhysicalKey, pressed: bool },
    /// Unicode character / text input separated from physical key presses.
    Text { text: String },
    /// Force-release all currently held modifier keys (sent on focus loss or disconnect).
    ReleaseAllModifiers,
}

/// Reason why the client requested an IDR keyframe (PLI).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyframeReason {
    Initial,
    PacketLoss,
    DecoderRecovery,
    Manual,
}

/// Maximum UTF-8 byte length allowed for an access password on the wire.
pub const MAX_ACCESS_PASSWORD_BYTES: usize = 128;

/// Checks whether a password carried on the wire meets length and control-character limits.
#[must_use]
pub fn is_valid_wire_access_password(password: &str) -> bool {
    !password.is_empty()
        && password.len() <= MAX_ACCESS_PASSWORD_BYTES
        && !password.chars().any(char::is_control)
}

/// Messages carried on the reliable bidirectional control QUIC stream.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum ControlMessage {
    UseSoftware,
    Displays {
        items: Vec<(u32, String)>,
        selected: u32,
    },
    SelectDisplay(u32),
    VideoStats {
        encode_ms: f32,
        dropped: u64,
    },
    HandshakeReq(HandshakeRequest),
    HandshakeResp(HandshakeResponse),
    Input(u64, InputEvent),
    Access {
        epoch: u64,
        control: bool,
        clipboard: bool,
    },
    ClipboardPreference {
        epoch: u64,
        enabled: bool,
    },
    RequestKeyframe {
        reason: KeyframeReason,
    },
    Ping {
        seq: u64,
        sent_us: u64,
    },
    Pong {
        seq: u64,
        sent_us: u64,
    },
    Disconnect {
        reason: String,
    },
    /// Sent only on an explicit in-session quality change.
    SetQuality {
        max_width: u32,
        max_height: u32,
        bitrate_kbps: u32,
    },
    /// Handshake carrying an unattended access password for hosts that allow it.
    HandshakeWithPassword {
        request: HandshakeRequest,
        password: String,
    },
}

impl std::fmt::Debug for ControlMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UseSoftware => f.write_str("UseSoftware"),
            Self::Displays { items, selected } => f
                .debug_struct("Displays")
                .field("items", items)
                .field("selected", selected)
                .finish(),
            Self::SelectDisplay(id) => f.debug_tuple("SelectDisplay").field(id).finish(),
            Self::VideoStats { encode_ms, dropped } => f
                .debug_struct("VideoStats")
                .field("encode_ms", encode_ms)
                .field("dropped", dropped)
                .finish(),
            Self::HandshakeReq(req) => f.debug_tuple("HandshakeReq").field(req).finish(),
            Self::HandshakeResp(resp) => f.debug_tuple("HandshakeResp").field(resp).finish(),
            Self::Input(epoch, ev) => f.debug_tuple("Input").field(epoch).field(ev).finish(),
            Self::Access {
                epoch,
                control,
                clipboard,
            } => f
                .debug_struct("Access")
                .field("epoch", epoch)
                .field("control", control)
                .field("clipboard", clipboard)
                .finish(),
            Self::ClipboardPreference { epoch, enabled } => f
                .debug_struct("ClipboardPreference")
                .field("epoch", epoch)
                .field("enabled", enabled)
                .finish(),
            Self::RequestKeyframe { reason } => f
                .debug_struct("RequestKeyframe")
                .field("reason", reason)
                .finish(),
            Self::Ping { seq, sent_us } => f
                .debug_struct("Ping")
                .field("seq", seq)
                .field("sent_us", sent_us)
                .finish(),
            Self::Pong { seq, sent_us } => f
                .debug_struct("Pong")
                .field("seq", seq)
                .field("sent_us", sent_us)
                .finish(),
            Self::Disconnect { reason } => f
                .debug_struct("Disconnect")
                .field("reason", reason)
                .finish(),
            Self::SetQuality {
                max_width,
                max_height,
                bitrate_kbps,
            } => f
                .debug_struct("SetQuality")
                .field("max_width", max_width)
                .field("max_height", max_height)
                .field("bitrate_kbps", bitrate_kbps)
                .finish(),
            Self::HandshakeWithPassword { request, .. } => f
                .debug_struct("HandshakeWithPassword")
                .field("request", request)
                .field("password", &"<redacted>")
                .finish(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Capabilities, CodecKind, ColorSpace, HostOs, PROTOCOL_VERSION, PixelFormat,
        decode_control_message, encode_control_message,
    };

    fn sample_request() -> HandshakeRequest {
        HandshakeRequest {
            protocol_version: PROTOCOL_VERSION,
            session_token: [0x5A; 16],
            client_name: "neardesk-client".into(),
            capabilities: Capabilities {
                profiles: vec![(CodecKind::H264, PixelFormat::Nv12)],
                max_width: 1920,
                max_height: 1200,
                max_fps: 60,
                color_space: ColorSpace::Bt709Limited,
                os: HostOs::Linux,
            },
        }
    }

    #[test]
    fn quality_message_is_appended_and_round_trips() {
        let msg = ControlMessage::SetQuality {
            max_width: 2560,
            max_height: 1600,
            bitrate_kbps: 10000,
        };
        let bytes = postcard::to_allocvec(&msg).unwrap();
        assert_eq!(bytes[0], 13);
        assert_eq!(postcard::from_bytes::<ControlMessage>(&bytes).unwrap(), msg);
    }

    #[test]
    fn handshake_with_password_is_appended_and_redacted_in_debug() {
        let req = sample_request();
        let legacy = ControlMessage::HandshakeReq(req.clone());
        let legacy_bytes = postcard::to_allocvec(&legacy).unwrap();
        let req_bytes = postcard::to_allocvec(&req).unwrap();
        // HandshakeReq stays at discriminant 4 with identical payload layout.
        assert_eq!(legacy_bytes[0], 4);
        assert_eq!(&legacy_bytes[1..], req_bytes.as_slice());

        let secret = "S3cret-Pass!99";
        let msg = ControlMessage::HandshakeWithPassword {
            request: req.clone(),
            password: secret.into(),
        };
        let bytes = postcard::to_allocvec(&msg).unwrap();
        assert_eq!(bytes[0], 14);
        assert_eq!(postcard::from_bytes::<ControlMessage>(&bytes).unwrap(), msg);

        let framed = encode_control_message(&msg).unwrap();
        let len = u32::from_be_bytes(framed[..4].try_into().unwrap()) as usize;
        assert_eq!(len, bytes.len());
        let decoded = decode_control_message(&framed[4..]).unwrap();
        assert_eq!(decoded, msg);

        let debug = format!("{msg:?}");
        assert!(!debug.contains(secret));
        assert!(debug.contains("HandshakeWithPassword"));
        assert!(debug.contains("redacted"));
    }

    #[test]
    fn wire_password_validation_rejects_empty_overlong_and_control_chars() {
        assert!(!is_valid_wire_access_password(""));
        assert!(!is_valid_wire_access_password("abc\0def"));
        assert!(!is_valid_wire_access_password("abc\ndef"));
        assert!(!is_valid_wire_access_password("abc\rdef"));
        assert!(!is_valid_wire_access_password("abc\tdef"));
        assert!(!is_valid_wire_access_password(&"a".repeat(129)));
        assert!(is_valid_wire_access_password(&"a".repeat(128)));
        assert!(is_valid_wire_access_password("Ab3#xy9!"));
    }
}
