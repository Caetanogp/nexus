//! An answer cut into sentences as it streams, so the voice says the first one while the rest is still written.
//!
//! A sentence ends at `.`, `!`, `?` or `…` (with any closing quote, bracket or emphasis) before a space, or at a line
//! break. A stop inside a number (3.5), after an abbreviation (e.g., Dr.), inside a URL or inside code does not end
//! one, nor does an ordered list's "1.". A sentence past [`LONG_CLAUSE`] characters ends at its next `;`, `:` or `,`.
//! A code block or a table is one piece, said as where it is ([`spoken`]).

use super::spoken::spoken_text_in;

/// A sentence this long with no end yet is cut at its next clause mark.
pub const LONG_CLAUSE: usize = 200;

/// Words that end with a stop that does not end the sentence, lower case and without their stop.
const ABBREVIATIONS: &[&str] = &[
    "e.g", "i.e", "dr", "mr", "mrs", "ms", "prof", "sr", "jr", "st", "vs", "fig", "approx", "inc", "ltd", "cf", "al",
    "no",
];

/// Marks that may close a sentence after its stop.
fn closes(c: char) -> bool {
    matches!(
        c,
        '.' | '!' | '?' | '…' | '"' | '\'' | '”' | '’' | ')' | ']' | '*' | '_'
    )
}

/// Cuts streamed Markdown into whole sentences (or blocks) as they complete.
#[derive(Debug, Default)]
pub struct Splitter {
    rest: String,
}

impl Splitter {
    /// Add the next piece of the answer; returns the sentences it completed, as written (Markdown).
    pub fn push(&mut self, delta: &str) -> Vec<String> {
        self.rest.push_str(delta);
        self.cut(false)
    }

    /// The answer ended: returns what is left as the last sentences.
    pub fn finish(&mut self) -> Vec<String> {
        self.cut(true)
    }

    fn cut(&mut self, end: bool) -> Vec<String> {
        let mut out = Vec::new();
        while let Some(at) = next_end(&self.rest, end) {
            let piece = self.rest[..at].trim();
            if !piece.is_empty() {
                out.push(piece.to_string());
            }
            self.rest.drain(..at);
            if self.rest.is_empty() {
                break;
            }
        }
        out
    }
}

/// `text` cut into sentences at once: [`Splitter`] on a whole text.
pub fn split(text: &str) -> Vec<String> {
    let mut splitter = Splitter::default();
    let mut out = splitter.push(text);
    out.extend(splitter.finish());
    out
}

/// One cut sentence as the voice says it: its Markdown read out (`spoken_text`), and no stray emphasis or code marks
/// from a cut inside them. Empty when nothing in it is said.
#[cfg(test)]
pub fn spoken(piece: &str) -> String {
    spoken_in(piece, "thread")
}

/// [`spoken`], naming `place` as where the code and tables are.
pub fn spoken_in(piece: &str, place: &str) -> String {
    spoken_text_in(piece, place)
        .replace(['*', '`'], "")
        .replace("__", "")
        .trim()
        .to_string()
}

/// The byte just after the first whole sentence or block of `text`, or `None` while it is not whole yet. At the `end`
/// of the answer, what is left is whole.
fn next_end(text: &str, end: bool) -> Option<usize> {
    if text.is_empty() {
        return None;
    }
    let all = || end.then_some(text.len());
    let (line, complete) = match text.find('\n') {
        Some(at) => (&text[..at], true),
        None => (text, false),
    };
    if line.trim().is_empty() {
        return if complete { Some(line.len() + 1) } else { all() };
    }
    let head = line.trim_start();
    if head.starts_with("```") || head.starts_with("~~~") {
        return fence_end(text, &head[..3]).or_else(all);
    }
    if head.starts_with('|') {
        return table_end(text).or_else(all);
    }
    match prose_end(line, complete) {
        Some(Cut::At(at)) => Some(at),
        Some(Cut::Wait) => all(),
        None if complete => Some(line.len() + 1),
        None => all(),
    }
}

/// The byte after a code block's closing fence line, once it came.
fn fence_end(text: &str, fence: &str) -> Option<usize> {
    let mut at = text.find('\n')? + 1;
    loop {
        let rest = &text[at..];
        let (line, complete) = match rest.find('\n') {
            Some(end) => (&rest[..end], true),
            None => (rest, false),
        };
        if line.trim_start().starts_with(fence) {
            return complete.then_some(at + line.len() + 1);
        }
        if !complete {
            return None;
        }
        at += line.len() + 1;
    }
}

/// The byte where a table's rows end: the start of the first line that is not a row, once it came.
fn table_end(text: &str) -> Option<usize> {
    let mut at = 0;
    loop {
        let rest = &text[at..];
        let Some(end) = rest.find('\n') else {
            // The last line is still coming: a row, or not yet known.
            let head = rest.trim_start();
            return (!head.is_empty() && !head.starts_with('|')).then_some(at);
        };
        if !rest[..end].trim_start().starts_with('|') {
            return Some(at);
        }
        at += end + 1;
    }
}

enum Cut {
    /// The sentence ends at this byte.
    At(usize),
    /// A stop at the end of what came: whether it ends the sentence shows with the next character.
    Wait,
}

/// The first sentence end in one line of prose. `complete`: the line's break came.
fn prose_end(line: &str, complete: bool) -> Option<Cut> {
    let mut code = false;
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    for (k, &(at, c)) in chars.iter().enumerate() {
        if c == '`' {
            code = !code;
            continue;
        }
        if code {
            continue;
        }
        if matches!(c, '.' | '!' | '?' | '…') {
            // Past the stop's own run and its closing marks.
            let mut j = k + 1;
            while j < chars.len() && closes(chars[j].1) {
                j += 1;
            }
            let Some(&(after, next)) = chars.get(j) else {
                // The stop ends the line: the break ends it, or the next character tells.
                return (!complete).then_some(Cut::Wait);
            };
            if !next.is_whitespace() {
                continue;
            }
            if c == '.' && !ends_sentence(&line[..at], &line[after..], complete) {
                continue;
            }
            return Some(Cut::At(after));
        }
        if matches!(c, ';' | ':' | ',')
            && line[..at].chars().count() >= LONG_CLAUSE
            && chars.get(k + 1).is_some_and(|(_, next)| next.is_whitespace())
        {
            return Some(Cut::At(at + c.len_utf8()));
        }
    }
    None
}

/// Whether a `.` after `before` ends the sentence, given what follows it (`after` starts with the space).
fn ends_sentence(before: &str, after: &str, complete: bool) -> bool {
    let word = before
        .rsplit(|c: char| c.is_whitespace() || matches!(c, '(' | '[' | '*' | '_' | '"' | '“'))
        .next()
        .unwrap_or_default();
    // An ordered list's number: "1." at the line's start.
    if before.trim().chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    if is_abbreviation(word) {
        return false;
    }
    // A lower-case word after the stop continues the sentence ("approx. five"). Until it comes, the stop ends it only
    // once the line is whole.
    match after.trim_start().chars().next() {
        Some(next) => !next.is_lowercase(),
        None => complete,
    }
}

fn is_abbreviation(word: &str) -> bool {
    let lower = word.to_lowercase();
    if ABBREVIATIONS.contains(&lower.as_str()) {
        return true;
    }
    // An initial ("J.") or dotted letters ("U.S", "a.m").
    let parts: Vec<&str> = lower.split('.').collect();
    !lower.is_empty()
        && parts
            .iter()
            .all(|part| (1..=2).contains(&part.chars().count()) && part.chars().all(char::is_alphabetic))
        && (parts.len() > 1 || lower.chars().count() == 1)
}

#[cfg(test)]
#[path = "sentences_tests.rs"]
mod tests;
