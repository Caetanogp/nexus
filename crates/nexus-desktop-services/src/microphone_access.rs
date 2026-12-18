//! Whether Nexus may use the microphone. macOS opens the microphone even after the person said no, and then gives
//! silence with no error: dictation and voice mode would listen and hear nothing. So both ask here before they open
//! it, and say "Nexus can't use the microphone." when the answer is no ([`crate::dictation::Problem::Denied`]).
//!
//! macOS asks once, with the system's prompt; after a no the person changes the answer in System Settings › Privacy &
//! Security › Microphone ([`crate::microphones::open_privacy_settings`]). Other systems have no answer to read here:
//! opening the microphone tells.
//!
//! [`allowed`] blocks while the prompt is up: the microphone's own thread calls it.

/// The system's answer for Nexus and the microphone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Granted,
    /// The person has not been asked yet.
    NotAsked,
    /// The person said no, or a policy on this Mac forbids it.
    Denied,
}

/// Whether the microphone may open now. The first time on macOS this shows the system's prompt and waits for the
/// answer.
pub fn allowed() -> bool {
    decide(platform::status(), platform::opened_as_app(), platform::ask)
}

/// `status` is the system's answer and `ask` shows its prompt. A process that was not opened as Nexus.app (a
/// development build, or one started from a terminal) reads the answer of the app that started it, not Nexus's: it
/// neither asks nor refuses, and opens the microphone as before.
fn decide(status: Access, as_app: bool, ask: impl FnOnce() -> Access) -> bool {
    match status {
        Access::Granted => true,
        _ if !as_app => true,
        Access::Denied => false,
        Access::NotAsked => ask() == Access::Granted,
    }
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod platform {
    use std::sync::mpsc;
    use std::time::Duration;

    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};

    use super::Access;

    pub use nexus_desktop_record::opened_as_app;

    pub fn status() -> Access {
        // SAFETY: a constant of AVFoundation, set when the framework loads.
        let Some(audio) = (unsafe { AVMediaTypeAudio }) else {
            return Access::Granted;
        };
        // SAFETY: a class method that takes the media type's constant.
        let status = unsafe { AVCaptureDevice::authorizationStatusForMediaType(audio) };
        if status == AVAuthorizationStatus::Authorized {
            Access::Granted
        } else if status == AVAuthorizationStatus::NotDetermined {
            Access::NotAsked
        } else {
            Access::Denied
        }
    }

    pub fn ask() -> Access {
        // SAFETY: as in `status`.
        let Some(audio) = (unsafe { AVMediaTypeAudio }) else {
            return Access::Granted;
        };
        let (send, receive) = mpsc::channel::<bool>();
        let handler = RcBlock::new(move |granted: Bool| {
            let _ = send.send(granted.as_bool());
        });
        // SAFETY: the block lives until the call returns and is copied by the framework.
        unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &handler) };
        // The person answers the system's prompt. Two minutes without an answer reads as not yet: the next try asks
        // again, or reads the answer given since.
        match receive.recv_timeout(Duration::from_secs(120)) {
            Ok(true) => Access::Granted,
            Ok(false) => Access::Denied,
            Err(_) => Access::NotAsked,
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::Access;

    pub fn status() -> Access {
        Access::Granted
    }

    pub fn opened_as_app() -> bool {
        true
    }

    pub fn ask() -> Access {
        Access::Granted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn never() -> Access {
        panic!("the person is not asked")
    }

    #[test]
    fn a_granted_microphone_opens_without_asking() {
        assert!(decide(Access::Granted, true, never));
        assert!(decide(Access::Granted, false, never));
    }

    #[test]
    fn a_denied_microphone_does_not_open_and_nobody_is_asked_again() {
        assert!(!decide(Access::Denied, true, never));
    }

    #[test]
    fn the_first_time_the_person_is_asked_and_their_answer_decides() {
        assert!(decide(Access::NotAsked, true, || Access::Granted));
        assert!(!decide(Access::NotAsked, true, || Access::Denied));
    }

    #[test]
    fn a_prompt_left_unanswered_does_not_open_the_microphone() {
        assert!(!decide(Access::NotAsked, true, || Access::NotAsked));
    }

    #[test]
    fn a_build_not_opened_as_the_app_neither_asks_nor_refuses() {
        assert!(decide(Access::NotAsked, false, never));
        assert!(decide(Access::Denied, false, never));
    }
}
