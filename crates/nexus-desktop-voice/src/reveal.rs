//! When each spoken word shows, so the caption reveals the answer word by word with the voice. A word is a run of
//! text between spaces, counted the same way by the voice, the call and the caption.
//!
//! The times come, in order: from the Gateway's word timings when it sends them; else spread over the sentence's
//! audio by characters; the system voice reports each word as it says it (`speaker.rs`).

use serde::Deserialize;

/// One word's time in a sentence's audio, in seconds, as the Gateway sends it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct WordTime {
    #[serde(default)]
    pub text: String,
    pub start: f64,
    #[serde(default)]
    pub end: f64,
}

pub fn word_count(text: &str) -> usize {
    text.split_whitespace().count()
}

/// When each word of `text` starts, spread over `duration` seconds by its characters (a word and its space).
pub fn spread(text: &str, duration: f64) -> Vec<f64> {
    let words: Vec<usize> = text.split_whitespace().map(|word| word.chars().count() + 1).collect();
    let total: usize = words.iter().sum();
    if total == 0 {
        return Vec::new();
    }
    let mut at = 0;
    words
        .iter()
        .map(|length| {
            let start = duration.max(0.) * at as f64 / total as f64;
            at += length;
            start
        })
        .collect()
}

/// When each word of `text` starts, from the Gateway's `timings`. Its words may be cut differently ("64.50" as two):
/// each of ours takes the time of the one at the same share of the list. `None` without timings.
pub fn timed(text: &str, timings: &[WordTime]) -> Option<Vec<f64>> {
    let ours = word_count(text);
    if timings.is_empty() || ours == 0 {
        return None;
    }
    let theirs = timings.len();
    Some((0..ours).map(|k| timings[k * theirs / ours].start.max(0.)).collect())
}

/// How many words have begun at `time` seconds into the audio.
pub fn begun(starts: &[f64], time: f64) -> usize {
    starts.iter().take_while(|start| **start <= time).count()
}

/// The first `words` words of `text`: the byte range of the last of them, the one being said. With no word begun,
/// an empty range at 0; past the last word, the last word.
pub fn current_word(text: &str, words: usize) -> std::ops::Range<usize> {
    let mut found = 0..0;
    let mut seen = 0;
    let mut start = None;
    for (at, c) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
        match (c.is_whitespace(), start) {
            (false, None) => start = Some(at),
            (true, Some(begin)) => {
                if seen == words {
                    break;
                }
                found = begin..at;
                seen += 1;
                start = None;
            }
            _ => {}
        }
    }
    found
}

/// What has been said of `text` once `words` words began: up to the end of the last of them.
pub fn said_through(text: &str, words: usize) -> &str {
    &text[..current_word(text, words).end]
}

/// How many words of `text` begin at or before the UTF-16 offset `at` (the system voice's word position).
pub fn words_through_utf16(text: &str, at: usize) -> usize {
    let mut units = 0;
    let mut count = 0;
    let mut in_word = false;
    for c in text.chars() {
        if c.is_whitespace() {
            in_word = false;
        } else if !in_word {
            in_word = true;
            if units > at {
                break;
            }
            count += 1;
        }
        units += c.len_utf16();
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn plain_audio_spreads_the_words_over_its_duration_by_characters() {
        // "I" (2 with its space), "booked" (7), "it." (4): 13 in all, over 1.3 s.
        let starts = spread("I booked it.", 1.3);
        assert_eq!(starts.len(), 3);
        assert!(
            close(starts[0], 0.) && close(starts[1], 0.2) && close(starts[2], 0.9),
            "{starts:?}"
        );
        // Driven by the player's clock: nothing before the first start, then word by word.
        assert_eq!(begun(&starts, 0.), 1);
        assert_eq!(begun(&starts, 0.19), 1);
        assert_eq!(begun(&starts, 0.2), 2);
        assert_eq!(begun(&starts, 1.3), 3);
        assert!(spread("   ", 1.).is_empty());
    }

    #[test]
    fn the_gateways_word_timings_set_the_reveal() {
        let timing = |start: f64| WordTime {
            text: String::new(),
            start,
            end: start + 0.1,
        };
        let starts = timed("Sure, it is.", &[timing(0.05), timing(0.4), timing(0.7)]).expect("timings");
        assert_eq!(starts, [0.05, 0.4, 0.7]);
        assert_eq!(begun(&starts, 0.), 0, "the first word shows when it is said");
        assert_eq!(begun(&starts, 0.5), 2);
        // The Gateway cut "64.50" as two words: ours take the time at the same share.
        let starts = timed(
            "About 64.50 dollars.",
            &[timing(0.), timing(0.3), timing(0.5), timing(0.9)],
        )
        .expect("timings");
        assert_eq!(starts, [0., 0.3, 0.5]);
        assert_eq!(timed("Hi.", &[]), None);
    }

    #[test]
    fn the_caption_ends_at_the_word_being_said() {
        let text = "One  two three.";
        assert_eq!(current_word(text, 0), 0..0);
        assert_eq!(&text[current_word(text, 2)], "two");
        assert_eq!(said_through(text, 2), "One  two");
        assert_eq!(said_through(text, 3), text);
        assert_eq!(said_through(text, 9), text, "past the end, all of it");
        assert_eq!(said_through(text, 0), "");
    }

    #[test]
    fn the_system_voices_position_counts_the_words_begun() {
        let text = "Héllo there, you.";
        assert_eq!(words_through_utf16(text, 0), 1);
        assert_eq!(words_through_utf16(text, 6), 2);
        assert_eq!(words_through_utf16(text, 100), 3);
    }
}
