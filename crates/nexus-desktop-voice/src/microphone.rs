//! The call's microphone. On macOS it opens through Apple's voice-processing I/O (`voice_io.rs`), which cancels what
//! the Mac's own speakers play: the microphone does not hear Nexus's voice, and the person can talk over it. Elsewhere,
//! and when voice processing cannot serve the call, it is dictation's microphone (`dictation::capture`), as before.
//!
//! Voice processing always listens to the system's default input. A person who chose another microphone in Settings
//! keeps it, through dictation's path, without echo cancellation.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use tokio::sync::{mpsc, oneshot};

use nexus_desktop_services::dictation::{DictationEvent, Problem};
use nexus_desktop_services::microphones::{Choice, Microphones};

/// Which path opens the call's microphone.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Path {
    /// Apple's voice-processing I/O, on the default input, with echo cancellation.
    VoiceProcessing,
    /// Dictation's path (cpal, or PipeWire on Linux): the chosen microphone, no echo cancellation.
    Dictation,
}

/// The path for `choice`, the microphone chosen in Settings. `supported` says whether this system has voice
/// processing; `microphones` reads the connected ones, only when a choice needs checking.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn path(supported: bool, choice: Option<&Choice>, microphones: impl FnOnce() -> Microphones) -> Path {
    if !supported {
        return Path::Dictation;
    }
    let Some(choice) = choice else {
        return Path::VoiceProcessing;
    };
    let microphones = microphones();
    // A chosen microphone that is not connected leaves the default, which voice processing uses too.
    match microphones.find(&choice.id) {
        Some(found) if microphones.default.as_deref() != Some(found.name.as_str()) => Path::Dictation,
        _ => Path::VoiceProcessing,
    }
}

/// Read the call's microphone until `running` goes false: mono, 16 kHz, 16-bit, in ~100ms chunks, with its level
/// through `emit`. Voice processing when [`path`] picks it and it starts; dictation's path otherwise.
pub fn capture(
    choice: Option<Choice>,
    audio: mpsc::UnboundedSender<Vec<i16>>,
    opened: oneshot::Sender<Result<(), Problem>>,
    running: Arc<AtomicBool>,
    emit: Arc<dyn Fn(DictationEvent) + Send + Sync>,
) {
    // Voice processing, too, hears silence when the person refused the microphone (`microphone_access.rs`).
    if !nexus_desktop_services::microphone_access::allowed() {
        let _ = opened.send(Err(Problem::Denied));
        return;
    }
    #[cfg(target_os = "macos")]
    if path(true, choice.as_ref(), nexus_desktop_services::microphones::list) == Path::VoiceProcessing {
        let level = {
            let emit = emit.clone();
            move |rms| emit(DictationEvent::Level(rms))
        };
        let to_ears = audio.clone();
        let sink = move |rate: u32| -> super::voice_io::Sink {
            let mut resampler = nexus_desktop_services::dictation::Resampler::new(rate, to_ears, level);
            Box::new(move |samples: &[f32]| resampler.push(samples.iter().copied()))
        };
        match super::voice_io::VoiceUnit::open(nexus_desktop_services::dictation::RATE, sink) {
            Ok(unit) => {
                // The ears stopped waiting: nobody listens.
                if opened.send(Ok(())).is_err() {
                    return;
                }
                while running.load(std::sync::atomic::Ordering::SeqCst) {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                drop(unit);
                return;
            }
            Err(failure) => {
                log::warn!("voice processing did not start ({failure}): the microphone opens without echo cancellation")
            }
        }
    }
    nexus_desktop_services::dictation::capture(choice, audio, opened, running, emit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_desktop_services::dictation::{CHUNK, RATE, Resampler};
    use nexus_desktop_services::microphones::Microphone;

    fn microphones(default: &str, names: &[&str]) -> Microphones {
        Microphones {
            default: Some(default.into()),
            list: names
                .iter()
                .map(|&name| Microphone {
                    id: name.into(),
                    name: name.into(),
                    kind: nexus_desktop_services::microphones::Kind::Other,
                })
                .collect(),
        }
    }

    fn choice(name: &str) -> Choice {
        Choice {
            id: name.into(),
            name: name.into(),
        }
    }

    #[test]
    fn voice_processing_serves_the_default_microphone() {
        let connected = || microphones("MacBook Pro Microphone", &["MacBook Pro Microphone", "USB Mic"]);
        let unread = || -> Microphones { panic!("no choice: nothing to check") };
        assert_eq!(path(true, None, unread), Path::VoiceProcessing);
        assert_eq!(
            path(true, Some(&choice("MacBook Pro Microphone")), connected),
            Path::VoiceProcessing
        );
        // Gone: the default stands in, as in dictation.
        assert_eq!(path(true, Some(&choice("AirPods")), connected), Path::VoiceProcessing);
    }

    #[test]
    fn another_chosen_microphone_keeps_dictations_path() {
        let connected = || microphones("MacBook Pro Microphone", &["MacBook Pro Microphone", "USB Mic"]);
        assert_eq!(path(true, Some(&choice("USB Mic")), connected), Path::Dictation);
    }

    #[test]
    fn without_voice_processing_every_choice_takes_dictations_path() {
        let unread = || -> Microphones { panic!("unsupported: nothing to check") };
        assert_eq!(path(false, None, unread), Path::Dictation);
        assert_eq!(path(false, Some(&choice("USB Mic")), unread), Path::Dictation);
    }

    #[test]
    fn voice_processing_audio_at_16k_passes_through_as_pcm() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let levels = std::sync::Mutex::new(Vec::new());
        let mut resampler = Resampler::new(RATE, tx, |level| levels.lock().unwrap().push(level));
        let wave: Vec<f32> = (0..CHUNK).map(|i| if i % 2 == 0 { 0.5 } else { -0.5 }).collect();
        resampler.push(wave.iter().copied());
        let chunk = rx.try_recv().expect("a chunk");
        assert_eq!(chunk.len(), CHUNK);
        assert_eq!(
            &chunk[..2],
            &[(0.5 * i16::MAX as f32) as i16, (-0.5 * i16::MAX as f32) as i16]
        );
        // RMS 0.5, scaled ×4 and capped: a full meter.
        assert_eq!(levels.lock().unwrap().as_slice(), &[1.0]);
    }

    #[test]
    fn audio_at_48k_comes_down_to_16k() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut resampler = Resampler::new(48_000, tx, |_| {});
        resampler.push(std::iter::repeat_n(0.25, CHUNK * 3));
        let chunk = rx.try_recv().expect("a chunk");
        assert_eq!(chunk.len(), CHUNK);
        assert!(
            chunk
                .iter()
                .all(|&sample| (sample as f32 / i16::MAX as f32 - 0.25).abs() < 0.01)
        );
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn loud_samples_are_clamped_not_wrapped() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut resampler = Resampler::new(RATE, tx, |_| {});
        resampler.push(std::iter::repeat_n(1.5, CHUNK));
        assert!(rx.try_recv().expect("a chunk").iter().all(|&sample| sample == i16::MAX));
    }
}
