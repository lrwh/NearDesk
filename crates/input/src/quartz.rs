//! Quartz-only injection. No layout lookup, AppKit objects or synchronous dispatch.
use crate::{InputError, InputInjector, mac_keys::code};
use core_graphics::{
    event::{
        CGEvent, CGEventFlags as Flags, CGEventTapLocation, CGEventType as Kind,
        CGMouseButton as Button, EventField, ScrollEventUnit,
    },
    event_source::{CGEventSource, CGEventSourceStateID},
    geometry::CGPoint,
};
use neardesk_protocol::{MouseButton, PhysicalKey};
use std::{
    ffi::c_void,
    time::{Duration, Instant},
};

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFBooleanFalse: *const c_void;
    static kCFBooleanTrue: *const c_void;
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
    fn CFDictionaryCreate(
        allocator: *const c_void,
        keys: *const *const c_void,
        values: *const *const c_void,
        num_values: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> *const c_void;
    fn CFRelease(cf: *const c_void);
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    static kAXTrustedCheckOptionPrompt: *const c_void;
    fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: *const c_void) -> u8;
}

pub fn accessibility_trusted() -> bool {
    // SAFETY: read-only process query without arguments or an authorization prompt.
    unsafe { AXIsProcessTrusted() != 0 }
}

fn check_accessibility(prompt: bool) -> bool {
    // SAFETY: CoreFoundation and HIServices option constants are valid for the life
    // of the process; CFDictionaryCreate retains the single key/value pair using the
    // standard CFType callbacks, and the dictionary is released immediately after use.
    unsafe {
        let keys = [kAXTrustedCheckOptionPrompt];
        let values = [if prompt {
            kCFBooleanTrue
        } else {
            kCFBooleanFalse
        }];
        let options = CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            1,
            (&raw const kCFTypeDictionaryKeyCallBacks).cast(),
            (&raw const kCFTypeDictionaryValueCallBacks).cast(),
        );
        if options.is_null() {
            return AXIsProcessTrusted() != 0;
        }
        let trusted = AXIsProcessTrustedWithOptions(options) != 0;
        CFRelease(options);
        trusted
    }
}

pub fn request_accessibility() -> bool {
    check_accessibility(true)
}

pub struct NativeInjector {
    keys: Vec<PhysicalKey>,
    buttons: Vec<MouseButton>,
    caps: bool,
    last_point: Option<CGPoint>,
    click: Option<(MouseButton, Instant, CGPoint, i64)>,
}

fn failed(_: ()) -> InputError {
    InputError::InjectFailed("Quartz event unavailable".into())
}
fn source() -> Result<CGEventSource, InputError> {
    CGEventSource::new(CGEventSourceStateID::CombinedSessionState).map_err(failed)
}
fn button_id(button: MouseButton) -> (Button, i64) {
    match button {
        MouseButton::Left => (Button::Left, 0),
        MouseButton::Right => (Button::Right, 1),
        MouseButton::Middle => (Button::Center, 2),
        MouseButton::Back => (Button::Center, 3),
        MouseButton::Forward => (Button::Center, 4),
    }
}
impl NativeInjector {
    pub fn new() -> Result<Self, InputError> {
        if !accessibility_trusted() {
            return Err(InputError::InitFailed("需要辅助功能权限".into()));
        }
        let flags = CGEvent::new(source()?).map_err(failed)?.get_flags();
        Ok(Self {
            keys: vec![],
            buttons: vec![],
            caps: flags.contains(Flags::CGEventFlagAlphaShift),
            click: None,
            last_point: None,
        })
    }
    fn flags(&self) -> Flags {
        use PhysicalKey::*;
        let mut bits = if self.caps { 0x10000 } else { 0 };
        // Include both the device-independent flags and left/right NX masks.
        for key in &self.keys {
            bits |= match key {
                ControlLeft => 0x40001,
                ControlRight => 0x42000,
                ShiftLeft => 0x20002,
                ShiftRight => 0x20004,
                AltLeft => 0x80020,
                AltRight => 0x80040,
                MetaLeft => 0x100008,
                MetaRight => 0x100010,
                _ => 0,
            };
        }
        Flags::from_bits_retain(bits)
    }
    fn post(&self, event: CGEvent) {
        event.set_flags(self.flags());
        event.post(CGEventTapLocation::HID);
    }
}

impl InputInjector for NativeInjector {
    fn key(&mut self, key: PhysicalKey, down: bool) -> Result<(), InputError> {
        let vk = code(key);
        let event = CGEvent::new_keyboard_event(source()?, vk, down).map_err(failed)?;
        if down {
            if !self.keys.contains(&key) {
                self.keys.push(key);
                if key == PhysicalKey::CapsLock {
                    self.caps = !self.caps;
                }
            }
        } else {
            self.keys.retain(|k| *k != key);
        }
        let extra = match vk {
            114 => Flags::CGEventFlagHelp | Flags::CGEventFlagSecondaryFn,
            123..=126 => Flags::CGEventFlagNumericPad | Flags::CGEventFlagSecondaryFn,
            96..=122 => Flags::CGEventFlagSecondaryFn,
            _ => Flags::empty(),
        };
        event.set_flags(self.flags() | extra);
        event.post(CGEventTapLocation::HID);
        Ok(())
    }
    fn text(&mut self, text: &str) -> Result<(), InputError> {
        let src = source()?;
        for ch in text.chars() {
            let key = match ch {
                '\t' => Some(PhysicalKey::Tab),
                '\r' | '\n' => Some(PhysicalKey::Enter),
                _ => None,
            };
            for down in [true, false] {
                let event =
                    CGEvent::new_keyboard_event(src.clone(), key.map(code).unwrap_or(0), down)
                        .map_err(failed)?;
                if key.is_none() {
                    event.set_string(ch.encode_utf8(&mut [0; 4]));
                }
                event.set_flags(Flags::empty());
                event.post(CGEventTapLocation::HID);
            }
        }
        Ok(())
    }
    fn move_mouse_abs(&mut self, x: i32, y: i32) -> Result<(), InputError> {
        let (kind, button) = match self.buttons.last() {
            None => (Kind::MouseMoved, MouseButton::Left),
            Some(MouseButton::Left) => (Kind::LeftMouseDragged, MouseButton::Left),
            Some(MouseButton::Right) => (Kind::RightMouseDragged, MouseButton::Right),
            Some(b) => (Kind::OtherMouseDragged, *b),
        };
        let (id, index) = button_id(button);
        let point = CGPoint::new(x.into(), y.into());
        let event = CGEvent::new_mouse_event(source()?, kind, point, id).map_err(failed)?;
        event.set_integer_value_field(EventField::MOUSE_EVENT_BUTTON_NUMBER, index);
        self.last_point = Some(point);
        self.post(event);
        Ok(())
    }
    fn reset_pointer(&mut self) {
        for button in std::mem::take(&mut self.buttons) {
            let _ = self.mouse_button(button, false);
        }
        self.click = None;
        self.last_point = None;
    }
    fn mouse_button(&mut self, button: MouseButton, down: bool) -> Result<(), InputError> {
        let point = crate::button_point(self.last_point, || {
            CGEvent::new(source()?)
                .map(|event| event.location())
                .map_err(failed)
        })?;
        let kind = match (button, down) {
            (MouseButton::Left, true) => Kind::LeftMouseDown,
            (MouseButton::Left, false) => Kind::LeftMouseUp,
            (MouseButton::Right, true) => Kind::RightMouseDown,
            (MouseButton::Right, false) => Kind::RightMouseUp,
            (_, true) => Kind::OtherMouseDown,
            (_, false) => Kind::OtherMouseUp,
        };
        let (id, index) = button_id(button);
        let event = CGEvent::new_mouse_event(source()?, kind, point, id).map_err(failed)?;
        self.buttons.retain(|b| *b != button);
        if down {
            self.buttons.push(button);
            let count = match self.click {
                Some((b, time, last, n))
                    if b == button
                        && time.elapsed() < Duration::from_millis(500)
                        && (point.x - last.x).abs() < 4.
                        && (point.y - last.y).abs() < 4. =>
                {
                    n + 1
                }
                _ => 1,
            };
            self.click = Some((button, Instant::now(), point, count));
        }
        event.set_integer_value_field(EventField::MOUSE_EVENT_BUTTON_NUMBER, index);
        event.set_integer_value_field(
            EventField::MOUSE_EVENT_CLICK_STATE,
            self.click.map_or(1, |c| c.3),
        );
        self.post(event);
        Ok(())
    }
    fn mouse_wheel(&mut self, x: f32, y: f32) -> Result<(), InputError> {
        let steps = |d: f32| d.round().clamp(-120., 120.) as i32;
        self.post(
            CGEvent::new_scroll_event(source()?, ScrollEventUnit::LINE, 2, steps(y), -steps(x), 0)
                .map_err(failed)?,
        );
        Ok(())
    }
}
impl Drop for NativeInjector {
    fn drop(&mut self) {
        self.reset_pointer();
        for key in self.keys.clone().into_iter().rev() {
            let _ = self.key(key, false);
        }
    }
}

#[test]
fn accessibility_options_query_matches_preflight() {
    assert_eq!(check_accessibility(false), accessibility_trusted());
}
