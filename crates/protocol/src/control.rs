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

/// Messages carried on the reliable bidirectional control QUIC stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
