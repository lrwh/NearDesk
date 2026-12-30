//! Read-only startup check. Only an explicit button click requests access or opens System Settings.
#[cfg(target_os = "macos")]
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(target_os = "macos")]
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

#[cfg(target_os = "macos")]
static SCREEN_PROMPTED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Permissions {
    pub screen: bool,
    pub accessibility: bool,
}

#[derive(Clone, Copy)]
pub enum Pane {
    Screen,
    Accessibility,
}

impl Permissions {
    pub fn missing(self) -> bool {
        !self.screen || !self.accessibility
    }

    #[cfg(target_os = "macos")]
    pub fn detect() -> Option<Self> {
        Some(Self {
            // SAFETY: this parameterless preflight query does not request access.
            screen: unsafe { CGPreflightScreenCaptureAccess() },
            accessibility: neardesk_input::accessibility_trusted(),
        })
    }
    #[cfg(not(target_os = "macos"))]
    pub fn detect() -> Option<Self> {
        None
    }
}
impl Pane {
    #[cfg(any(target_os = "macos", test))]
    fn url(self) -> &'static str {
        match self {
            Self::Screen => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
            }
            Self::Accessibility => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
            }
        }
    }
    #[cfg(target_os = "macos")]
    fn request_prompt(self) -> bool {
        match self {
            Self::Screen => {
                // SAFETY: preflight is read-only; CGRequestScreenCaptureAccess registers the
                // running binary with TCC and shows macOS's own "Open System Settings" dialog
                // once per process. A second click falls through to opening System Settings
                // directly in case macOS suppressed the prompt for a previously denied entry.
                unsafe {
                    if !CGPreflightScreenCaptureAccess()
                        && !SCREEN_PROMPTED.swap(true, Ordering::Relaxed)
                    {
                        let _ = CGRequestScreenCaptureAccess();
                        return true;
                    }
                }
                false
            }
            Self::Accessibility => {
                if !neardesk_input::accessibility_trusted() {
                    let _ = neardesk_input::request_accessibility();
                    return true;
                }
                false
            }
        }
    }
    pub fn open(self) -> bool {
        #[cfg(target_os = "macos")]
        {
            if self.request_prompt() {
                return true;
            }
            std::process::Command::new("/usr/bin/open")
                .arg(self.url())
                .status()
                .is_ok_and(|status| status.success())
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }
}

#[test]
fn permission_check_and_recheck() {
    for screen in [false, true] {
        for accessibility in [false, true] {
            let status = Permissions {
                screen,
                accessibility,
            };
            assert_eq!(status.missing(), !(screen && accessibility));
        }
    }
    #[cfg(not(target_os = "macos"))]
    assert!(Permissions::detect().is_none());
    assert!(Pane::Screen.url().ends_with("?Privacy_ScreenCapture"));
    assert!(
        Pane::Accessibility
            .url()
            .ends_with("?Privacy_Accessibility")
    );
}
