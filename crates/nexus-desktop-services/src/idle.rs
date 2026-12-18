//! How long ago the person last used this computer's keyboard or mouse, and whether its screen is locked, as the OS
//! says. For the presence that keeps phone pushes away while the person is here (`phone_presence.rs`).
//!
//! - macOS: CoreGraphics' seconds since any input in the login session, and `CGSSessionScreenIsLocked` in the
//!   session's dictionary.
//! - Windows: `GetLastInputInfo`. The lock is not read: unknown counts as unlocked.
//! - Linux and the rest: not known ([`seen`] is None).

use std::time::Duration;

/// What the OS says about the person now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seen {
    /// Since the last keyboard or mouse input.
    pub idle: Duration,
    pub locked: bool,
}

/// The person's input and the screen's lock now. None where this OS does not say.
pub fn seen() -> Option<Seen> {
    imp::seen()
}

#[cfg(target_os = "macos")]
mod imp {
    use std::time::Duration;

    use core_foundation::base::{CFType, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
    use core_foundation::string::CFString;

    use super::Seen;

    /// `kCGEventSourceStateCombinedSessionState`: every input source of the login session.
    const COMBINED_SESSION: i32 = 0;
    /// `kCGAnyInputEventType`.
    const ANY_INPUT: u32 = !0;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
        fn CGSessionCopyCurrentDictionary() -> CFDictionaryRef;
    }

    pub(super) fn seen() -> Option<Seen> {
        // SAFETY: plain C calls with constant arguments; neither keeps a pointer.
        let seconds = unsafe { CGEventSourceSecondsSinceLastEventType(COMBINED_SESSION, ANY_INPUT) };
        if !seconds.is_finite() || seconds < 0.0 {
            return None;
        }
        Some(Seen {
            idle: Duration::from_secs_f64(seconds),
            locked: locked(),
        })
    }

    /// Whether the login session's screen is locked. The key is there only while it is.
    fn locked() -> bool {
        // SAFETY: a Copy function: the dictionary is ours, released when the wrapper drops. Null when there is no
        // session (a process outside the login session), which reads as unlocked.
        let raw = unsafe { CGSessionCopyCurrentDictionary() };
        if raw.is_null() {
            return false;
        }
        let session: CFDictionary<CFString, CFType> = unsafe { CFDictionary::wrap_under_create_rule(raw) };
        session
            .find(CFString::from_static_string("CGSSessionScreenIsLocked"))
            .and_then(|value| value.downcast::<CFBoolean>())
            .is_some_and(bool::from)
    }
}

#[cfg(windows)]
mod imp {
    use std::time::Duration;

    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    use super::Seen;

    pub(super) fn seen() -> Option<Seen> {
        let mut info = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        // SAFETY: `info` is a valid LASTINPUTINFO with its size set, as the call asks.
        if unsafe { GetLastInputInfo(&mut info) } == 0 {
            return None;
        }
        // SAFETY: no arguments. Both counts wrap every 49.7 days, so the difference wraps too.
        let now = unsafe { GetTickCount() };
        Some(Seen {
            idle: Duration::from_millis(u64::from(now.wrapping_sub(info.dwTime))),
            locked: false,
        })
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod imp {
    pub(super) fn seen() -> Option<super::Seen> {
        None
    }
}
