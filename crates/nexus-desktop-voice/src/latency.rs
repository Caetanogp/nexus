//! How long a voice turn waits before Nexus is heard, for the debug log: from the ask to its first text, its first whole
//! sentence, the first audio bytes and the first sound.

use std::time::Instant;

#[derive(Clone, Debug)]
pub struct Latency {
    asked: Instant,
    first_text: Option<Instant>,
    first_sentence: Option<Instant>,
    first_bytes: Option<Instant>,
    first_sound: Option<Instant>,
    logged: bool,
}

impl Latency {
    pub fn asked(at: Instant) -> Latency {
        Latency {
            asked: at,
            first_text: None,
            first_sentence: None,
            first_bytes: None,
            first_sound: None,
            logged: false,
        }
    }

    pub fn text(&mut self, at: Instant) {
        self.first_text.get_or_insert(at);
    }

    pub fn sentence(&mut self, at: Instant) {
        self.first_sentence.get_or_insert(at);
    }

    /// The voice's first audio bytes and first sound, as it reports them; earlier ones belong to another turn.
    pub fn voice(&mut self, bytes: Option<Instant>, sound: Option<Instant>) {
        if let Some(bytes) = bytes.filter(|at| *at >= self.asked) {
            self.first_bytes.get_or_insert(bytes);
        }
        if let Some(sound) = sound.filter(|at| *at >= self.asked) {
            self.first_sound.get_or_insert(sound);
        }
    }

    /// The line to log, once, when the first sound played.
    pub fn take_line(&mut self) -> Option<String> {
        if self.logged || self.first_sound.is_none() {
            return None;
        }
        self.logged = true;
        let ms = |at: Option<Instant>| match at {
            Some(at) => format!("{} ms", at.saturating_duration_since(self.asked).as_millis()),
            None => "-".into(),
        };
        Some(format!(
            "voice turn: first text {}, first sentence {}, first audio {}, first sound {}",
            ms(self.first_text),
            ms(self.first_sentence),
            ms(self.first_bytes),
            ms(self.first_sound)
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn it_logs_each_wait_from_the_ask_once_the_first_sound_played() {
        let asked = Instant::now();
        let at = |ms: u64| asked + Duration::from_millis(ms);
        let mut latency = Latency::asked(asked);
        latency.text(at(400));
        latency.text(at(500));
        latency.sentence(at(700));
        assert_eq!(latency.take_line(), None, "nothing until the first sound");
        // A sound from before the ask is another turn's.
        latency.voice(Some(asked - Duration::from_millis(5)), None);
        latency.voice(Some(at(1_200)), Some(at(1_260)));
        assert_eq!(
            latency.take_line().as_deref(),
            Some("voice turn: first text 400 ms, first sentence 700 ms, first audio 1200 ms, first sound 1260 ms")
        );
        assert_eq!(latency.take_line(), None, "logged once");
    }
}
