//! The system voice: the Mac's speech synthesizer (AppKit's `NSSpeechSynthesizer`). Nexus speaks with the Gateway's
//! voice (`gateway_voice.rs`), and with this one when the Gateway has none. It takes the best English voice installed,
//! a premium or enhanced one, unless the person's own default already is one.
//! It runs on the main thread, where AppKit wants it. The pane polls whether it still speaks, and how far: its delegate
//! hears each word as the synthesizer starts it (`willSpeakWord`), so the caption follows the voice. It has no meter,
//! so the pane pulses the level per word.
//!
//! Voice mode is built for macOS only. Elsewhere the voice says nothing, and the composer shows no voice button.

use std::time::Instant;

/// How far a voice got with what it says now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Progress {
    /// The words of the utterance begun so far, the one being said included. `None`: the voice cannot tell.
    pub words: Option<usize>,
    /// Its loudness now, 0 to 1, when it can measure it.
    pub loudness: Option<f32>,
    /// When the utterance's first audio bytes came, and when its first sound played.
    pub first_bytes: Option<Instant>,
    pub first_sound: Option<Instant>,
}

/// What the pane needs of a voice. An utterance starts with `speak`, may grow with `more` while the answer streams,
/// and ends once said after `close`. A voice that cannot grow one says only what `speak` gave it.
pub trait Speaker {
    /// Start a new utterance with `text`; false when it could not start.
    fn speak(&mut self, text: &str) -> bool;
    /// Add the next sentences to the utterance under way.
    fn more(&mut self, _text: &str) {}
    /// Nothing more comes for this utterance.
    fn close(&mut self) {}
    /// Stop at once, and drop what is queued.
    fn stop(&mut self);
    /// Whether it still speaks, or waits for more of an utterance not closed.
    fn speaking(&self) -> bool;
    fn progress(&self) -> Progress {
        Progress::default()
    }
}

/// Whether this build has voice mode.
pub const BUILT: bool = cfg!(target_os = "macos");

/// The system's voice.
// Elsewhere `SystemVoice` is a unit struct; on macOS it has fields, so one `default()` serves both.
#[allow(clippy::default_constructed_unit_structs)]
pub fn system() -> Box<dyn Speaker> {
    Box::new(SystemVoice::default())
}

// AVSpeechSynthesizer is AVFAudio's, a framework this app does not link yet; NSSpeechSynthesizer is AppKit's and says
// the same system voices. Its deprecation is only that pointer.
#[cfg(target_os = "macos")]
#[derive(Default)]
#[allow(deprecated)]
struct SystemVoice {
    synthesizer: Option<objc2::rc::Retained<objc2_app_kit::NSSpeechSynthesizer>>,
    /// The synthesizer's delegate: it holds it weakly.
    words: Option<objc2::rc::Retained<words::WordWatch>>,
    text: String,
}

#[cfg(target_os = "macos")]
#[allow(deprecated)]
impl Speaker for SystemVoice {
    fn speak(&mut self, text: &str) -> bool {
        if self.synthesizer.is_none() {
            let synthesizer = objc2_app_kit::NSSpeechSynthesizer::new();
            if let Some(voice) = best_installed_voice() {
                synthesizer.setVoice(Some(&objc2_foundation::NSString::from_str(&voice)));
            }
            self.words = words::watch(&synthesizer);
            self.synthesizer = Some(synthesizer);
        }
        let Some(synthesizer) = &self.synthesizer else {
            return false;
        };
        synthesizer.stopSpeaking();
        if let Some(words) = &self.words {
            words.reset();
        }
        self.text = text.to_string();
        synthesizer.startSpeakingString(&objc2_foundation::NSString::from_str(text))
    }

    fn stop(&mut self) {
        if let Some(synthesizer) = &self.synthesizer {
            synthesizer.stopSpeaking();
        }
    }

    fn speaking(&self) -> bool {
        self.synthesizer
            .as_ref()
            .is_some_and(|synthesizer| synthesizer.isSpeaking())
    }

    fn progress(&self) -> Progress {
        Progress {
            words: self.words.as_ref().map(|words| match words.at() {
                Some(at) => super::reveal::words_through_utf16(&self.text, at),
                None => 0,
            }),
            ..Progress::default()
        }
    }
}

/// The synthesizer's delegate, which keeps where the word being said starts.
#[cfg(target_os = "macos")]
#[allow(deprecated)]
mod words {
    use std::cell::Cell;

    use objc2::rc::Retained;
    use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
    use objc2_app_kit::{NSSpeechSynthesizer, NSSpeechSynthesizerDelegate};
    use objc2_foundation::{NSRange, NSString};

    define_class!(
        /// Hears each word the system voice starts.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "NexusVoiceWordWatch"]
        #[ivars = Cell<Option<usize>>]
        pub struct WordWatch;

        unsafe impl NSObjectProtocol for WordWatch {}

        unsafe impl NSSpeechSynthesizerDelegate for WordWatch {
            #[unsafe(method(speechSynthesizer:willSpeakWord:ofString:))]
            fn will_speak_word(&self, _sender: &NSSpeechSynthesizer, range: NSRange, _text: &NSString) {
                self.ivars().set(Some(range.location));
            }
        }
    );

    impl WordWatch {
        /// Where the word being said starts, in UTF-16 units; `None` before the first.
        pub fn at(&self) -> Option<usize> {
            self.ivars().get()
        }

        pub fn reset(&self) {
            self.ivars().set(None);
        }
    }

    /// Watch `synthesizer`'s words. `None` off the main thread.
    pub fn watch(synthesizer: &NSSpeechSynthesizer) -> Option<Retained<WordWatch>> {
        let mtm = MainThreadMarker::new()?;
        let this = WordWatch::alloc(mtm).set_ivars(Cell::new(None));
        // SAFETY: `NSObject`'s `init`, on a freshly allocated object.
        let watch: Retained<WordWatch> = unsafe { msg_send![super(this), init] };
        synthesizer.setDelegate(Some(ProtocolObject::from_ref(&*watch)));
        Some(watch)
    }
}

/// The best installed voice, when it is better than the person's default ([`best_voice`]).
#[cfg(target_os = "macos")]
#[allow(deprecated)]
fn best_installed_voice() -> Option<String> {
    use objc2_app_kit::{NSSpeechSynthesizer, NSVoiceLocaleIdentifier};
    let locale = |voice: &objc2_foundation::NSString| {
        let attributes = NSSpeechSynthesizer::attributesForVoice(voice);
        // SAFETY: the key is AppKit's own constant.
        let key = unsafe { NSVoiceLocaleIdentifier };
        attributes
            .objectForKey(key)
            .and_then(|value| value.downcast::<objc2_foundation::NSString>().ok())
            .map(|value| value.to_string())
            .unwrap_or_default()
    };
    let default = NSSpeechSynthesizer::defaultVoice();
    let voices: Vec<(String, String)> = NSSpeechSynthesizer::availableVoices()
        .iter()
        .map(|voice| (voice.to_string(), locale(&voice)))
        .collect();
    best_voice(&(default.to_string(), locale(&default)), &voices)
}

/// A voice's quality from its identifier: premium 2, enhanced 1, compact and the older ones 0. Only the Mac picks a
/// voice; elsewhere the tests read it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn quality(identifier: &str) -> u8 {
    let identifier = identifier.to_ascii_lowercase();
    if identifier.contains("premium") {
        2
    } else if identifier.contains("enhanced") {
        1
    } else {
        0
    }
}

/// The voice to use instead of `default` (`(identifier, locale)`), or `None` to keep it: the best premium or enhanced
/// English voice, in the default's own English when it has one (`en_US`, else any `en`). A default that is already
/// premium or enhanced is the person's choice, and stays.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn best_voice(default: &(String, String), voices: &[(String, String)]) -> Option<String> {
    if quality(&default.0) > 0 {
        return None;
    }
    let tag = |locale: &str| locale.to_ascii_lowercase().replace('-', "_");
    let want = match tag(&default.1) {
        locale if locale.starts_with("en") => locale,
        _ => "en_us".to_string(),
    };
    let mut best = None;
    let mut top = 0;
    for (identifier, locale) in voices {
        let locale = tag(locale);
        let fit = if locale == want {
            2
        } else if locale.split('_').next() == Some("en") {
            1
        } else {
            0
        };
        let quality = quality(identifier);
        if fit == 0 || quality == 0 {
            continue;
        }
        let score = fit * 10 + quality;
        if score > top {
            top = score;
            best = Some(identifier.clone());
        }
    }
    best
}

#[cfg(not(target_os = "macos"))]
#[derive(Default)]
struct SystemVoice;

#[cfg(not(target_os = "macos"))]
impl Speaker for SystemVoice {
    fn speak(&mut self, _: &str) -> bool {
        false
    }

    fn stop(&mut self) {}

    fn speaking(&self) -> bool {
        false
    }
}
