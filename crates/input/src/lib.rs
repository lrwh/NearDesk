//! Cross-platform input injection, safe normalized-to-pixel coordinate mapping,
//! modifier state tracking, and anti-stuck-key release on disconnect/focus loss.

use std::collections::BTreeSet;

use neardesk_protocol::{InputEvent, MouseButton, PhysicalKey};

#[cfg(not(target_os = "macos"))]
pub mod enigo_backend;
#[cfg(any(test, target_os = "macos"))]
mod mac_keys;
pub mod mock;
#[cfg(target_os = "macos")]
mod quartz;

#[cfg(not(target_os = "macos"))]
pub use enigo_backend::EnigoInjector as NativeInjector;
pub use mock::{MockInjector, RecordedAction};
#[cfg(target_os = "macos")]
pub use quartz::{NativeInjector, accessibility_trusted, request_accessibility};

/// Errors produced by input injection backends.
#[derive(Debug, thiserror::Error)]
pub enum InputError {
    #[error("input backend initialization failed: {0}")]
    InitFailed(String),

    #[error("input injection failed: {0}")]
    InjectFailed(String),
}

/// Geometry of the target display in desktop virtual coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplayGeometry {
    pub origin_x: i32,
    pub origin_y: i32,
    pub width: u32,
    pub height: u32,
}

impl DisplayGeometry {
    #[must_use]
    pub const fn new(origin_x: i32, origin_y: i32, width: u32, height: u32) -> Self {
        Self {
            origin_x,
            origin_y,
            width,
            height,
        }
    }
}

/// Safely maps normalized `[0.0, 1.0]` coordinates into target screen pixel coordinates.
///
/// Guarantees:
/// - Non-finite values (`NaN`, `±Inf`) default to `0.0`.
/// - Coordinates are clamped to `[0.0, 1.0]`.
/// - Result is bounded within `[origin, origin + size - 1]` (or `origin` if size is 0).
#[must_use]
pub fn map_normalized_to_pixel(geom: DisplayGeometry, norm_x: f32, norm_y: f32) -> (i32, i32) {
    let nx = if norm_x.is_finite() {
        norm_x.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let ny = if norm_y.is_finite() {
        norm_y.clamp(0.0, 1.0)
    } else {
        0.0
    };

    let max_x = geom.width.saturating_sub(1) as f64;
    let max_y = geom.height.saturating_sub(1) as f64;

    let offset_x = (f64::from(nx) * max_x).round() as i64;
    let offset_y = (f64::from(ny) * max_y).round() as i64;

    let px = i64::from(geom.origin_x)
        .saturating_add(offset_x)
        .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    let py = i64::from(geom.origin_y)
        .saturating_add(offset_y)
        .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    (px, py)
}

/// Canonical modifier keys tracked to prevent stuck keys on disconnect or focus loss.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ModifierKey {
    ControlLeft,
    ControlRight,
    ShiftLeft,
    ShiftRight,
    AltLeft,
    AltRight,
    MetaLeft,
    MetaRight,
}

impl ModifierKey {
    #[must_use]
    pub const fn from_physical(key: PhysicalKey) -> Option<Self> {
        match key {
            PhysicalKey::ControlLeft => Some(Self::ControlLeft),
            PhysicalKey::ControlRight => Some(Self::ControlRight),
            PhysicalKey::ShiftLeft => Some(Self::ShiftLeft),
            PhysicalKey::ShiftRight => Some(Self::ShiftRight),
            PhysicalKey::AltLeft => Some(Self::AltLeft),
            PhysicalKey::AltRight => Some(Self::AltRight),
            PhysicalKey::MetaLeft => Some(Self::MetaLeft),
            PhysicalKey::MetaRight => Some(Self::MetaRight),
            _ => None,
        }
    }

    #[must_use]
    pub const fn to_physical(self) -> PhysicalKey {
        match self {
            Self::ControlLeft => PhysicalKey::ControlLeft,
            Self::ControlRight => PhysicalKey::ControlRight,
            Self::ShiftLeft => PhysicalKey::ShiftLeft,
            Self::ShiftRight => PhysicalKey::ShiftRight,
            Self::AltLeft => PhysicalKey::AltLeft,
            Self::AltRight => PhysicalKey::AltRight,
            Self::MetaLeft => PhysicalKey::MetaLeft,
            Self::MetaRight => PhysicalKey::MetaRight,
        }
    }
}

/// Tracks pressed modifier keys and supports optional `Cmd <-> Ctrl` remapping across macOS and Linux/Windows.
#[derive(Debug, Default)]
pub struct ModifierTracker {
    held: BTreeSet<ModifierKey>,
    swap_cmd_ctrl: bool,
}

impl ModifierTracker {
    #[must_use]
    pub fn new(swap_cmd_ctrl: bool) -> Self {
        Self {
            held: BTreeSet::new(),
            swap_cmd_ctrl,
        }
    }

    /// Maps an incoming physical key (optionally swapping `Meta <-> Control`) and updates held modifier state.
    #[must_use]
    pub fn process_key(&mut self, code: PhysicalKey, pressed: bool) -> PhysicalKey {
        let mapped = if self.swap_cmd_ctrl {
            match code {
                PhysicalKey::ControlLeft => PhysicalKey::MetaLeft,
                PhysicalKey::ControlRight => PhysicalKey::MetaRight,
                PhysicalKey::MetaLeft => PhysicalKey::ControlLeft,
                PhysicalKey::MetaRight => PhysicalKey::ControlRight,
                other => other,
            }
        } else {
            code
        };

        if let Some(m) = ModifierKey::from_physical(mapped) {
            if pressed {
                self.held.insert(m);
            } else {
                self.held.remove(&m);
            }
        }
        mapped
    }

    /// Returns all currently pressed modifiers.
    #[must_use]
    pub fn held_modifiers(&self) -> Vec<PhysicalKey> {
        self.held.iter().map(|m| m.to_physical()).collect()
    }

    /// Drains and returns all currently held modifiers so they can be released cleanly.
    #[must_use]
    pub fn drain_held(&mut self) -> Vec<PhysicalKey> {
        let keys = self.held_modifiers();
        self.held.clear();
        keys
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }
}

/// Low-level platform input injection backend trait.
pub trait InputInjector: Send {
    fn reset_pointer(&mut self) {}

    fn move_mouse_abs(&mut self, x: i32, y: i32) -> Result<(), InputError>;
    fn mouse_button(&mut self, button: MouseButton, pressed: bool) -> Result<(), InputError>;
    fn mouse_wheel(&mut self, delta_x: f32, delta_y: f32) -> Result<(), InputError>;
    fn key(&mut self, code: PhysicalKey, pressed: bool) -> Result<(), InputError>;
    fn text(&mut self, text: &str) -> Result<(), InputError>;
}

/// High-level safe input controller that wraps any [`InputInjector`] with:
/// - Normalized `[0.0, 1.0]` -> multi-monitor pixel mapping
/// - Modifier key tracking + optional `Cmd <-> Ctrl` swap
/// - `release_all_modifiers()` on explicit command, focus loss, disconnect, or `Drop`
pub struct SafeInputInjector<I: InputInjector> {
    backend: I,
    geometry: DisplayGeometry,
    modifiers: ModifierTracker,
}

impl<I: InputInjector> SafeInputInjector<I> {
    #[must_use]
    pub fn new(backend: I, geometry: DisplayGeometry, swap_cmd_ctrl: bool) -> Self {
        Self {
            backend,
            geometry,
            modifiers: ModifierTracker::new(swap_cmd_ctrl),
        }
    }

    pub fn set_geometry(&mut self, geometry: DisplayGeometry) {
        if self.geometry != geometry {
            self.backend.reset_pointer();
            self.geometry = geometry;
        }
    }

    #[must_use]
    pub fn backend(&self) -> &I {
        &self.backend
    }

    #[must_use]
    pub fn held_modifiers(&self) -> Vec<PhysicalKey> {
        self.modifiers.held_modifiers()
    }

    /// Processes a protocol [`InputEvent`] and dispatches it safely to the underlying backend.
    pub fn handle_event(&mut self, event: &InputEvent) -> Result<(), InputError> {
        match event {
            InputEvent::MouseMove { x, y, .. } => {
                let (px, py) = map_normalized_to_pixel(self.geometry, *x, *y);
                self.backend.move_mouse_abs(px, py)
            }
            InputEvent::MouseButton { button, pressed } => {
                self.backend.mouse_button(*button, *pressed)
            }
            InputEvent::MouseWheel { delta_x, delta_y } => {
                self.backend.mouse_wheel(*delta_x, *delta_y)
            }
            InputEvent::Key { code, pressed } => {
                let mapped = self.modifiers.process_key(*code, *pressed);
                self.backend.key(mapped, *pressed)
            }
            InputEvent::Text { text } => self.backend.text(text),
            InputEvent::ReleaseAllModifiers => self.release_all_modifiers(),
        }
    }

    /// Releases every modifier key currently believed to be pressed down.
    pub fn release_all_modifiers(&mut self) -> Result<(), InputError> {
        self.backend.reset_pointer();
        let mut first_err = None;
        for key in self.modifiers.drain_held() {
            if let Err(e) = self.backend.key(key, false)
                && first_err.is_none()
            {
                first_err = Some(e);
            }
        }
        if let Some(err) = first_err {
            Err(err)
        } else {
            Ok(())
        }
    }
}

impl<I: InputInjector> Drop for SafeInputInjector<I> {
    fn drop(&mut self) {
        if !self.modifiers.is_empty()
            && let Err(e) = self.release_all_modifiers()
        {
            tracing::warn!("failed to release modifiers on drop: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use neardesk_protocol::{InputEvent, MouseButton, PhysicalKey};

    use crate::{
        DisplayGeometry, MockInjector, RecordedAction, SafeInputInjector, map_normalized_to_pixel,
    };

    #[test]
    fn normalized_coordinate_mapping_clamps_and_handles_multimonitor() {
        let primary = DisplayGeometry::new(0, 0, 1920, 1080);
        assert_eq!(map_normalized_to_pixel(primary, 0.0, 0.0), (0, 0));
        assert_eq!(map_normalized_to_pixel(primary, 1.0, 1.0), (1919, 1079));
        assert_eq!(map_normalized_to_pixel(primary, -0.5, 2.5), (0, 1079));
        assert_eq!(
            map_normalized_to_pixel(primary, f32::NAN, f32::INFINITY),
            (0, 0)
        );

        // Secondary monitor offset to the right of a 1920px primary display
        let secondary = DisplayGeometry::new(1920, -200, 2560, 1440);
        assert_eq!(map_normalized_to_pixel(secondary, 0.0, 0.0), (1920, -200));
        assert_eq!(
            map_normalized_to_pixel(secondary, 0.5, 0.5),
            (1920 + 1280, -200 + 720)
        );
        assert_eq!(
            map_normalized_to_pixel(secondary, 1.0, 1.0),
            (1920 + 2559, -200 + 1439)
        );
    }

    #[test]
    fn modifier_tracker_prevents_stuck_keys_on_release_all() {
        let mock = MockInjector::default();
        let geom = DisplayGeometry::new(0, 0, 1920, 1080);
        let mut safe = SafeInputInjector::new(mock, geom, false);

        safe.handle_event(&InputEvent::Key {
            code: PhysicalKey::ControlLeft,
            pressed: true,
        })
        .unwrap();
        safe.handle_event(&InputEvent::Key {
            code: PhysicalKey::ShiftLeft,
            pressed: true,
        })
        .unwrap();
        safe.handle_event(&InputEvent::Key {
            code: PhysicalKey::C,
            pressed: true,
        })
        .unwrap();
        assert_eq!(safe.held_modifiers().len(), 2);

        // Disconnect / focus loss triggers ReleaseAllModifiers
        safe.handle_event(&InputEvent::ReleaseAllModifiers).unwrap();
        assert!(safe.held_modifiers().is_empty());

        let actions = safe.backend().actions();
        assert!(actions.contains(&RecordedAction::Key(PhysicalKey::ControlLeft, false)));
        assert!(actions.contains(&RecordedAction::Key(PhysicalKey::ShiftLeft, false)));
    }

    #[test]
    fn cmd_ctrl_swap_and_mouse_events() {
        let mock = MockInjector::default();
        let geom = DisplayGeometry::new(100, 50, 1000, 500);
        let mut safe = SafeInputInjector::new(mock, geom, true);

        safe.handle_event(&InputEvent::Key {
            code: PhysicalKey::MetaLeft,
            pressed: true,
        })
        .unwrap();
        safe.handle_event(&InputEvent::MouseMove {
            x: 1.0,
            y: 0.0,
            display_id: 1,
        })
        .unwrap();
        safe.handle_event(&InputEvent::MouseButton {
            button: MouseButton::Right,
            pressed: true,
        })
        .unwrap();

        assert_eq!(safe.held_modifiers(), vec![PhysicalKey::ControlLeft]);
        safe.release_all_modifiers().unwrap();

        let actions = safe.backend().actions();
        assert_eq!(
            actions,
            &[
                RecordedAction::Key(PhysicalKey::ControlLeft, true),
                RecordedAction::MouseMove(1099, 50),
                RecordedAction::MouseButton(MouseButton::Right, true),
                RecordedAction::Key(PhysicalKey::ControlLeft, false),
            ]
        );
    }
}

// HID posting is asynchronous. Reading the system cursor immediately after a
// move can still yield the previous point, including during a drag.
#[cfg(any(test, target_os = "macos"))]
fn button_point<T, E>(last: Option<T>, current: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
    last.map_or_else(current, Ok)
}

#[test]
fn button_point_falls_back_only_before_motion() {
    assert_eq!(button_point(None, || Ok::<_, ()>((3, 4))), Ok((3, 4)));
    for point in [(-120, 20), (-80, 40)] {
        assert_eq!(
            button_point(Some(point), || Err("stale HID location")),
            Ok(point)
        );
    }
}
