//! Unified cross-platform screen capture abstraction with:
//! - `SyntheticCapturer` for headless CI, testing, and latency benchmarking
//! - Linux X11 backend (`x11rb`) + feature-gated Wayland portal/PipeWire backend
//! - macOS ScreenCaptureKit backend (`#[cfg(target_os = "macos")]`)
//! - Windows WGC backend (`#[cfg(target_os = "windows")]`)

use neardesk_protocol::PixelFormat;

#[cfg(any(test, target_os = "macos"))]
mod latest;
pub mod synthetic;

#[cfg(target_os = "linux")]
pub mod linux_wayland;
#[cfg(target_os = "linux")]
pub mod linux_x11;

#[cfg(target_os = "macos")]
pub mod macos;

#[cfg(target_os = "windows")]
pub mod windows;

pub use synthetic::SyntheticCapturer;

/// Errors produced by screen capture backends.
#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("no displays available")]
    NoDisplays,

    #[error("display {0} not found")]
    DisplayNotFound(u32),

    #[error("display session unavailable: {0}")]
    SessionUnavailable(String),

    #[error("permission denied: {0}")]
    PermissionDenied(String),

    #[error("capture backend error: {0}")]
    Backend(String),
}

/// Metadata describing an attached physical or virtual monitor.
#[derive(Debug, Clone, PartialEq)]
pub struct DisplayInfo {
    pub id: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub scale_factor: f32,
    pub is_primary: bool,
}

/// A single captured desktop frame.
#[derive(Debug, Clone)]
pub struct CapturedFrame {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub pixel_format: PixelFormat,
    /// Monotonic capture timestamp in microseconds.
    pub timestamp_us: u64,
    /// True if frame contents changed relative to the previous captured frame.
    pub changed: bool,
    pub data: std::sync::Arc<Vec<u8>>,
}

/// Unified screen capture trait implemented by every platform backend and `SyntheticCapturer`.
pub trait ScreenCapturer: Send {
    /// Present only for a user-approved RemoteDesktop portal session.
    fn portal_input(&self) -> Option<std::sync::mpsc::SyncSender<neardesk_protocol::InputEvent>> {
        None
    }

    fn displays(&self) -> &[DisplayInfo];
    fn selected_display(&self) -> &DisplayInfo;
    fn select_display(&mut self, display_id: u32) -> Result<(), CaptureError>;
    /// Select and configure atomically so a failed switch keeps the old stream.
    fn configure(
        &mut self,
        id: u32,
        _width: u32,
        _height: u32,
        _fps: u16,
    ) -> Result<(), CaptureError> {
        if id != self.selected_display().id {
            self.select_display(id)?;
        }
        Ok(())
    }
    /// Desktop coordinates may use logical points independently of video pixels.
    fn input_bounds(&self) -> (i32, i32, u32, u32) {
        let d = self.selected_display();
        (d.x, d.y, d.width, d.height)
    }
    fn capture_frame(&mut self) -> Result<CapturedFrame, CaptureError>;
}

/// Detected desktop display server / environment at runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DisplaySessionKind {
    LinuxX11 {
        display: String,
    },
    LinuxWayland {
        wayland_display: String,
        has_xwayland: bool,
    },
    MacOs,
    Windows,
    Headless,
}

/// Probes the runtime environment to determine which display session is active.
#[must_use]
pub fn detect_display_session() -> DisplaySessionKind {
    #[cfg(target_os = "macos")]
    {
        DisplaySessionKind::MacOs
    }
    #[cfg(target_os = "windows")]
    {
        DisplaySessionKind::Windows
    }
    #[cfg(target_os = "linux")]
    {
        let wayland = std::env::var("WAYLAND_DISPLAY")
            .ok()
            .filter(|v| !v.is_empty());
        let x11 = std::env::var("DISPLAY").ok().filter(|v| !v.is_empty());
        match (wayland, x11) {
            (Some(wayland_display), x11_opt) => DisplaySessionKind::LinuxWayland {
                wayland_display,
                has_xwayland: x11_opt.is_some(),
            },
            (None, Some(display)) => DisplaySessionKind::LinuxX11 { display },
            (None, None) => DisplaySessionKind::Headless,
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        DisplaySessionKind::Headless
    }
}

/// Creates the best available [`ScreenCapturer`] for the current host.
///
/// When `force_synthetic` is true, returns [`SyntheticCapturer`].
pub fn create_capturer(
    force_synthetic: bool,
    synthetic_width: u32,
    synthetic_height: u32,
) -> Result<Box<dyn ScreenCapturer>, CaptureError> {
    if force_synthetic {
        return Ok(Box::new(SyntheticCapturer::new(
            synthetic_width,
            synthetic_height,
        )));
    }

    match detect_display_session() {
        #[cfg(target_os = "linux")]
        DisplaySessionKind::LinuxX11 { .. } => {
            Ok(Box::new(linux_x11::X11Capturer::new()?))
        }
        #[cfg(target_os = "linux")]
        DisplaySessionKind::LinuxWayland {
            wayland_display,
            has_xwayland,
        } => {
            #[cfg(feature = "wayland-pipewire")]
            {
                tracing::info!(%wayland_display, has_xwayland,"Wayland detected");
                linux_wayland::portal_capturer()
            }
            #[cfg(not(feature = "wayland-pipewire"))]
            {
                if has_xwayland {
                    tracing::warn!(
                        wayland_display = %wayland_display,
                        "Wayland session detected without `wayland-pipewire` feature; attempting XWayland X11 capture fallback. \
                         XWayland may show a black screen. Use an X11 session for M1."
                    );
                    linux_x11::X11Capturer::new().map(|c| Box::new(c) as Box<dyn ScreenCapturer>)
                } else {
                    Err(CaptureError::SessionUnavailable(format!(
                        "Wayland session '{wayland_display}' detected without XWayland or `wayland-pipewire` feature. \
                         Rebuild with wayland-pipewire. Use X11 or --synthetic."
                    )))
                }
            }
        }
        #[cfg(target_os = "macos")]
        DisplaySessionKind::MacOs => Ok(Box::new(macos::MacOsScreenCapturer::new()?)),
        #[cfg(target_os = "windows")]
        DisplaySessionKind::Windows => Ok(Box::new(windows::WindowsScreenCapturer::new()?)),
        DisplaySessionKind::Headless => Err(CaptureError::SessionUnavailable(
            "No graphical display detected (DISPLAY / WAYLAND_DISPLAY unset). Pass `--synthetic` for headless capture."
                .to_string(),
        )),
        #[allow(unreachable_patterns)]
        _ => Err(CaptureError::SessionUnavailable(
            "Unsupported display session".to_string(),
        )),
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
/// Hash every channel, including small cursor or single-glyph changes.
#[must_use]
pub(crate) fn quick_frame_hash(data: &[u8]) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    h.write(data);
    h.finish()
}
