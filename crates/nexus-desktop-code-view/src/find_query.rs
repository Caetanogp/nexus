//! What a Code session's find looks for: the typed text and its options (match case, whole word, regular expression),
//! compiled once per keystroke and run on each block's text.
//!
//! The plain, any-case query is the chat's rule (`find_bar.rs`'s `find_ranges`, `nexus_workbench::find::text_ranges`),
//! so with the default options Code find matches what it matched before. Text and query are compared in NFC: a query
//! typed as "é" finds an "é" stored as "e" and a combining accent, and the marks land on the stored text's bytes.

use std::ops::Range;

use regex::{Regex, RegexBuilder};
use unicode_normalization::char::canonical_combining_class;
use unicode_normalization::{IsNormalized, UnicodeNormalization, is_nfc_quick};

pub use nexus_desktop_ui::find_bar::FindOptions;
use nexus_workbench::find::text_ranges as find_ranges;

/// The largest compiled regular expression find builds, so a pattern typed by mistake cannot use much memory.
const REGEX_SIZE_LIMIT: usize = 1 << 20;

/// A compiled query.
#[derive(Debug, Clone, Default)]
pub enum Query {
    /// Nothing typed: no matches.
    #[default]
    Empty,
    /// The text as typed, in NFC.
    Plain { needle: String, options: FindOptions },
    /// A regular expression, and whether matches must be whole words.
    Regex { regex: Regex, word: bool },
}

impl Query {
    /// Compile `typed` with `options`. Err carries the regex parser's message for the bar.
    pub fn new(typed: &str, options: FindOptions) -> Result<Self, String> {
        if typed.is_empty() {
            return Ok(Self::Empty);
        }
        let needle: String = typed.nfc().collect();
        if !options.regex {
            return Ok(Self::Plain { needle, options });
        }
        RegexBuilder::new(&needle)
            .case_insensitive(!options.case)
            .size_limit(REGEX_SIZE_LIMIT)
            .build()
            .map(|regex| Self::Regex {
                regex,
                word: options.word,
            })
            .map_err(|error| regex_message(&error))
    }

    /// Byte ranges of `text` on char boundaries, oldest first, without overlaps.
    pub fn ranges(&self, text: &str) -> Vec<Range<usize>> {
        if matches!(self, Self::Empty) || text.is_empty() {
            return Vec::new();
        }
        let ranges = match Normalized::of(text) {
            Normalized::Same => self.raw_ranges(text),
            Normalized::Changed { text: nfc, from } => map_back(self.raw_ranges(&nfc), &from),
        };
        if self.word() {
            ranges.into_iter().filter(|range| whole_word(text, range)).collect()
        } else {
            ranges
        }
    }

    fn word(&self) -> bool {
        match self {
            Self::Empty => false,
            Self::Plain { options, .. } => options.word,
            Self::Regex { word, .. } => *word,
        }
    }

    /// The ranges in `text`, already NFC, before the whole-word rule.
    fn raw_ranges(&self, text: &str) -> Vec<Range<usize>> {
        match self {
            Self::Empty => Vec::new(),
            Self::Plain { needle, options } if !options.case => find_ranges(text, needle),
            Self::Plain { needle, .. } => text
                .match_indices(needle.as_str())
                .map(|(at, found)| at..at + found.len())
                .collect(),
            Self::Regex { regex, .. } => regex
                .find_iter(text)
                .filter(|found| !found.is_empty())
                .map(|found| found.range())
                .collect(),
        }
    }
}

/// The regex parser's message on one line: its last line names the error ("unclosed group").
fn regex_message(error: &regex::Error) -> String {
    match error {
        regex::Error::CompiledTooBig(_) => "pattern too large".into(),
        _ => {
            let text = error.to_string();
            text.lines()
                .rev()
                .find_map(|line| line.trim().strip_prefix("error:").map(str::trim))
                .unwrap_or(text.lines().last().unwrap_or("invalid pattern").trim())
                .to_string()
        }
    }
}

/// A letter, digit or `_`.
fn word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// The match at `range` has no word char just before or just after it.
fn whole_word(text: &str, range: &Range<usize>) -> bool {
    let before = text[..range.start].chars().next_back();
    let after = text[range.end..].chars().next();
    !before.is_some_and(word_char) && !after.is_some_and(word_char)
}

/// A text in NFC, with where each of its bytes came from in the text as stored.
enum Normalized {
    /// Already NFC: search it as it is.
    Same,
    /// `from[i]` is the stored bytes that byte `i` of `text` was made from.
    Changed { text: String, from: Vec<Range<usize>> },
}

impl Normalized {
    fn of(stored: &str) -> Self {
        if is_nfc_quick(stored.chars()) == IsNormalized::Yes {
            return Self::Same;
        }
        let mut text = String::with_capacity(stored.len());
        let mut from = Vec::with_capacity(stored.len());
        for segment in segments(stored) {
            let before = text.len();
            text.extend(stored[segment.clone()].nfc());
            from.resize(from.len() + text.len() - before, segment);
        }
        if text == stored {
            Self::Same
        } else {
            Self::Changed { text, from }
        }
    }
}

/// `stored` cut where no char can compose with the one before it, so each piece normalises alone.
fn segments(stored: &str) -> Vec<Range<usize>> {
    let mut cuts = Vec::new();
    let mut start = 0;
    for (at, ch) in stored.char_indices() {
        let starter = canonical_combining_class(ch) == 0 && is_nfc_quick(std::iter::once(ch)) == IsNormalized::Yes;
        if at > start && starter {
            cuts.push(start..at);
            start = at;
        }
    }
    cuts.push(start..stored.len());
    cuts
}

/// Ranges found in the normalised text, as ranges of the stored text. Two that land in one stored piece merge.
fn map_back(ranges: Vec<Range<usize>>, from: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut mapped: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        let (Some(first), Some(last)) = (from.get(range.start), from.get(range.end.saturating_sub(1))) else {
            continue;
        };
        let stored = first.start..last.end;
        match mapped.last_mut() {
            Some(previous) if stored.start < previous.end => previous.end = previous.end.max(stored.end),
            _ => mapped.push(stored),
        }
    }
    mapped
}

#[cfg(test)]
mod tests {
    use super::{FindOptions, Query};

    fn ranges(typed: &str, options: FindOptions, text: &str) -> Vec<std::ops::Range<usize>> {
        Query::new(typed, options).expect("query").ranges(text)
    }

    const ANY: FindOptions = FindOptions {
        case: false,
        word: false,
        regex: false,
    };

    #[test]
    fn the_default_is_the_chats_rule() {
        let text = "The LOGIN test failed: login() threw. Relogin.";
        assert_eq!(
            ranges("login", ANY, text),
            nexus_workbench::find::text_ranges(text, "login")
        );
        assert_eq!(ranges("login", ANY, text).len(), 3);
        assert!(ranges("", ANY, text).is_empty());
        assert!(matches!(Query::new("", ANY), Ok(Query::Empty)));
    }

    #[test]
    fn match_case_skips_other_cases() {
        let case = FindOptions { case: true, ..ANY };
        assert_eq!(ranges("Login", case, "login Login LOGIN"), vec![6..11]);
        assert!(ranges("login", case, "LOGIN").is_empty());
    }

    #[test]
    fn whole_word_needs_a_non_word_char_on_each_side() {
        let word = FindOptions { word: true, ..ANY };
        let text = "login relogin login_retry (login) Login";
        assert_eq!(ranges("login", word, text), vec![0..5, 27..32, 34..39]);
        let both = FindOptions {
            case: true,
            word: true,
            regex: false,
        };
        assert_eq!(ranges("login", both, text), vec![0..5, 27..32]);
    }

    #[test]
    fn a_regex_ignores_case_unless_asked_and_skips_empty_matches() {
        let regex = FindOptions { regex: true, ..ANY };
        assert_eq!(ranges(r"retry_\w+", regex, "Retry_After retry_x"), vec![0..11, 12..19]);
        let cased = FindOptions { case: true, ..regex };
        assert_eq!(ranges(r"retry_\w+", cased, "Retry_After retry_x"), vec![12..19]);
        assert!(ranges("x*", regex, "abc").is_empty());
        assert_eq!(ranges("x*", regex, "axxb"), vec![1..3]);
        let word = FindOptions { word: true, ..regex };
        assert_eq!(ranges("log[a-z]*", word, "login relogin"), vec![0..5]);
    }

    #[test]
    fn a_regex_that_does_not_parse_says_why_on_one_line() {
        let regex = FindOptions { regex: true, ..ANY };
        let error = Query::new("retry_(after", regex).expect_err("unclosed group");
        assert!(error.contains("unclosed group"), "{error}");
        assert!(!error.contains('\n'));
        assert!(Query::new("retry_(after", ANY).is_ok());
        assert!(Query::new("a{100000}{100000}", regex).is_err());
    }

    #[test]
    fn nfc_and_nfd_find_each_other() {
        let nfc = "caf\u{e9} au lait";
        let nfd = "cafe\u{301} au lait";
        assert_eq!(ranges("caf\u{e9}", ANY, nfd), vec![0..6]);
        assert_eq!(ranges("cafe\u{301}", ANY, nfc), vec![0..5]);
        assert_eq!(ranges("\u{e9}", ANY, nfd), vec![3..6]);
        assert_eq!(ranges("lait", ANY, nfd), vec![10..14]);
        let regex = FindOptions { regex: true, ..ANY };
        assert_eq!(ranges("caf.", regex, nfd), vec![0..6]);
        let word = FindOptions { word: true, ..ANY };
        assert_eq!(ranges("caf\u{e9}", word, nfd), vec![0..6]);
        assert!(ranges("caf", word, nfd).is_empty());
    }

    #[test]
    fn a_dotted_capital_i_lands_on_char_boundaries() {
        let text = "\u{130}stanbul istanbul";
        let found = ranges("i", ANY, text);
        assert_eq!(found, vec![0..2, 10..11]);
        for range in &found {
            assert!(text.is_char_boundary(range.start) && text.is_char_boundary(range.end));
        }
        assert_eq!(ranges("\u{130}stanbul", ANY, text), vec![0..9]);
        let case = FindOptions { case: true, ..ANY };
        assert_eq!(ranges("i", case, text), vec![10..11]);
    }

    #[test]
    fn japanese_text_is_found_whole() {
        let text = "ログインのテストが失敗しました。ログイン";
        let found = ranges("ログイン", ANY, text);
        assert_eq!(found.len(), 2);
        assert_eq!(&text[found[0].clone()], "ログイン");
        assert_eq!(&text[found[1].clone()], "ログイン");
        // Hiragana with a voiced mark stored decomposed is found by the composed form.
        let decomposed = "か\u{3099}ぎ";
        assert_eq!(ranges("が", ANY, decomposed), vec![0..6]);
        let regex = FindOptions { regex: true, ..ANY };
        assert_eq!(ranges("テスト.", regex, text).len(), 1);
    }
}
