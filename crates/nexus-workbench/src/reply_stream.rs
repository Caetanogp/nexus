//! How an agent's streamed reply reaches the screen (Settings › Appearance › "Show replies"): paragraph by
//! paragraph (the default), whole when the reply is done, or word by word as the agent writes it.
//!
//! The filter sits where every driver's `Out::Delta` (Claude, Codex and the rest) is turned into a `wb:delta`, before
//! the screen hears of it. Only streamed text waits: tool calls, final texts and every other event pass as they come.
//! The final `Text` of a message replaces its draft, so the whole reply shows at its end in every mode.
//!
//! The paragraph boundaries follow T3 Code's `apps/server/src/orchestration-v2/assistantStreaming.ts`
//! (github.com/pingdotgg/t3code), rewritten here: a blank line ends a paragraph, a list item or an unindented heading
//! starts one, nothing inside an open code fence counts, and a bold `**Title:**` line waits for the text under it.
//! Text held back shows once its message has had no new text for [`IDLE_FLUSH`].

use crate::draft_boundary::DraftTarget;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// "Show replies": how a reply's text appears while the agent writes it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplyStreaming {
    /// A paragraph, list item or code block at a time.
    #[default]
    Paragraph,
    /// Nothing until the reply is done.
    Whole,
    /// Each piece as it arrives.
    Word,
}

impl ReplyStreaming {
    pub const ALL: [ReplyStreaming; 3] = [ReplyStreaming::Paragraph, ReplyStreaming::Whole, ReplyStreaming::Word];

    pub fn label(self) -> &'static str {
        match self {
            ReplyStreaming::Paragraph => "Paragraph by paragraph",
            ReplyStreaming::Whole => "When the reply is done",
            ReplyStreaming::Word => "Word by word",
        }
    }

    /// One line under the label.
    pub fn detail(self) -> &'static str {
        match self {
            ReplyStreaming::Paragraph => "Show each paragraph, list item or code block once it is complete.",
            ReplyStreaming::Whole => "Show the reply in one piece when the agent finishes it.",
            ReplyStreaming::Word => "Show the text as the agent writes it.",
        }
    }

    /// The stored id (`paragraph`, `whole`, `word`); anything else is None.
    pub fn parse(text: &str) -> Option<ReplyStreaming> {
        match text {
            "paragraph" => Some(ReplyStreaming::Paragraph),
            "whole" => Some(ReplyStreaming::Whole),
            "word" => Some(ReplyStreaming::Word),
            _ => None,
        }
    }

    pub(crate) fn to_u8(self) -> u8 {
        match self {
            ReplyStreaming::Paragraph => 0,
            ReplyStreaming::Whole => 1,
            ReplyStreaming::Word => 2,
        }
    }

    pub(crate) fn from_u8(value: u8) -> ReplyStreaming {
        match value {
            1 => ReplyStreaming::Whole,
            2 => ReplyStreaming::Word,
            _ => ReplyStreaming::Paragraph,
        }
    }
}

/// Held text shows after this long without new text in its message: long enough to ride out normal gaps between
/// pieces, short enough that text written before a long tool call does not look lost (T3's value).
pub const IDLE_FLUSH: Duration = Duration::from_millis(800);
/// Paragraph mode shows new text at most this often per message.
pub const PARAGRAPH_EVERY: Duration = Duration::from_millis(400);
/// A screen that read the log again gets the shown text back this soon.
const RESEND_AFTER: Duration = Duration::from_millis(50);

/// A streamed message: its id and the sub-agent call it belongs to (None: the main answer).
pub(crate) use crate::draft_boundary::DraftKey as Key;

/// The streamed messages of one running session, and what the screen has of each.
#[derive(Debug, Default)]
pub(crate) struct ReplyFilter {
    tracks: HashMap<Key, Track>,
}

#[derive(Debug)]
struct Track {
    /// The message's text so far.
    text: String,
    /// What the screen has.
    shown: String,
    /// When text last went to the screen (paragraph mode's pace).
    at: Option<Instant>,
    /// When held text shows on its own; None: it waits for the message's end.
    due: Option<Instant>,
    /// The screen read the log again and lost its draft: `shown` goes out again at `due`.
    resend: bool,
    scan: Scan,
}

impl Track {
    fn held(&self) -> bool {
        self.text != self.shown
    }
}

impl ReplyFilter {
    /// The message `key`'s text so far is `text`: what the screen should show now, or None to show nothing new.
    pub(crate) fn delta(&mut self, mode: ReplyStreaming, key: &Key, text: &str, now: Instant) -> Option<String> {
        let track = self.tracks.entry(key.clone()).or_insert_with(|| Track {
            text: String::new(),
            shown: String::new(),
            at: None,
            due: None,
            resend: false,
            scan: Scan::default(),
        });
        if !text.starts_with(track.text.as_str()) {
            // The agent rewrote its text: scan it again from the start.
            track.scan = Scan::default();
        }
        track.text = text.to_string();
        match mode {
            ReplyStreaming::Word => {
                track.shown = track.text.clone();
                track.at = Some(now);
                if !track.resend {
                    track.due = None;
                }
                Some(track.shown.clone())
            }
            ReplyStreaming::Whole => {
                track.due = None;
                None
            }
            ReplyStreaming::Paragraph => {
                track.due = Some(now + IDLE_FLUSH);
                if track
                    .at
                    .is_some_and(|at| now.saturating_duration_since(at) < PARAGRAPH_EVERY)
                {
                    return None;
                }
                track.scan.advance(&track.text);
                let ready = &track.text[..track.scan.ready(&track.text).unwrap_or(0)];
                // An idle flush may already show more than the next boundary: never take text back. A rewrite is no
                // prefix and replaces what shows.
                if track.shown.starts_with(ready) {
                    return None;
                }
                track.shown = ready.to_string();
                track.at = Some(now);
                track.resend = false;
                Some(track.shown.clone())
            }
        }
    }

    /// Held text whose message has been quiet for [`IDLE_FLUSH`], and shown text a screen lost, due by `now`: counted
    /// as shown.
    pub(crate) fn due(&mut self, now: Instant) -> Vec<(Key, String)> {
        let mut out = Vec::new();
        for (key, track) in &mut self.tracks {
            if track.due.is_none_or(|due| due > now) {
                continue;
            }
            track.due = None;
            if track.resend {
                track.resend = false;
                if !track.shown.is_empty() {
                    out.push((key.clone(), track.shown.clone()));
                }
                // Text still held waits for its own idle flush.
                if track.held() {
                    track.due = Some(now + IDLE_FLUSH);
                }
                continue;
            }
            if track.held() {
                track.shown = track.text.clone();
                track.at = Some(now);
                out.push((key.clone(), track.shown.clone()));
            }
        }
        out
    }

    /// When [`ReplyFilter::due`] next has something; None: nothing waits on a clock.
    pub(crate) fn next_due(&self) -> Option<Instant> {
        self.tracks
            .values()
            .filter(|track| track.resend || track.held())
            .filter_map(|track| track.due)
            .min()
    }

    /// The messages `ends` picks are over (turn end, stop, error): their held text, and they are forgotten.
    pub(crate) fn finish(&mut self, target: DraftTarget<'_>) -> Vec<(Key, String)> {
        let mut out = Vec::new();
        self.tracks.retain(|key, track| {
            if !target.matches(&key.0, key.1.as_deref()) {
                return true;
            }
            if track.held() {
                out.push((key.clone(), std::mem::take(&mut track.text)));
            }
            false
        });
        out
    }

    /// Settle drafts without publishing any held text.
    pub(crate) fn discard(&mut self, target: DraftTarget<'_>) {
        target.remove_from(&mut self.tracks);
    }

    pub(crate) fn withdraw(&mut self, target: DraftTarget<'_>) -> Vec<Key> {
        let mut visible = Vec::new();
        self.tracks.retain(|(id, parent), track| {
            if !target.matches(id, parent.as_deref()) {
                return true;
            }
            if !track.shown.is_empty() {
                visible.push((id.clone(), parent.clone()));
            }
            false
        });
        visible.sort();
        visible
    }

    pub(crate) fn published(&mut self, key: &Key) {
        if let Some(track) = self.tracks.get_mut(key)
            && track.resend
        {
            track.resend = false;
            track.due = None;
        }
    }

    /// The screen read the log again and has no draft: each message's shown text goes out again soon.
    pub(crate) fn screen_reloaded(&mut self, now: Instant) {
        for track in self.tracks.values_mut() {
            if !track.shown.is_empty() {
                track.resend = true;
                track.due = Some(track.due.map_or(now + RESEND_AFTER, |due| due.min(now + RESEND_AFTER)));
            }
        }
    }
}

/// An open code fence: its marker's character and length, its indent, and for a fence opened on a list item's line
/// the column its content must keep (0: none).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fence {
    marker: u8,
    len: usize,
    indent: usize,
    min_indent: usize,
}

/// What is known of a message's complete lines. Every position is a byte offset into its text.
#[derive(Debug, Default, Clone)]
struct Scan {
    /// How much of the text was read.
    read: usize,
    /// Where the line not yet complete starts.
    line_start: usize,
    fence: Option<Fence>,
    /// The latest point where a paragraph ends, if any.
    boundary: Option<usize>,
    /// The last complete line is a heading or a bold title with nothing under it yet.
    title_waits: bool,
}

impl Scan {
    /// Reads the complete lines of `text` past what was read (`text` extends what was read before).
    fn advance(&mut self, text: &str) {
        let mut from = self.read.max(self.line_start);
        while let Some(found) = text[from..].find('\n') {
            let newline = from + found;
            let line = text[self.line_start..newline].trim_end_matches([' ', '\t', '\r']);
            self.line(line, newline);
            self.line_start = newline + 1;
            from = self.line_start;
        }
        self.read = text.len();
    }

    fn line(&mut self, line: &str, newline: usize) {
        let first = self.line_start == 0;
        if let Some(fence) = self.fence
            && fence.min_indent > 0
            && !line.is_empty()
            && indent_of(line).1 < fence.min_indent
        {
            // A fence opened on a list item ends with the item.
            self.fence = None;
        }
        if self.fence.is_none() && !first && !self.title_waits && list_item_start(line) {
            self.boundary = Some(self.line_start);
        }
        if let Some((indent, marker, len, bare)) = fence_of(line) {
            match self.fence {
                None => {
                    self.fence = Some(Fence {
                        marker,
                        len,
                        indent,
                        min_indent: 0,
                    });
                    self.title_waits = false;
                }
                // CommonMark: a closing fence uses the same character, is at least as long, sits at most three
                // columns deeper and carries no info string.
                Some(open) if marker == open.marker && len >= open.len && indent <= open.indent + 3 && bare => {
                    self.fence = None;
                    self.boundary = Some(newline + 1);
                }
                Some(_) => {}
            }
        } else if self.fence.is_none()
            && let Some((marker, len, indent)) = list_item_fence(line)
        {
            self.fence = Some(Fence {
                marker,
                len,
                indent,
                min_indent: indent,
            });
            self.title_waits = false;
        } else if self.fence.is_none() && line.trim_matches([' ', '\t']).is_empty() && !first {
            if !self.title_waits {
                self.boundary = Some(newline + 1);
            }
        } else if self.fence.is_none() {
            if !first && !self.title_waits && top_level_heading(line) {
                self.boundary = Some(self.line_start);
            }
            self.title_waits = section_title(line);
        }
    }

    /// Where the text can be cut now: the last boundary, or the start of a list item being written (the incomplete
    /// line is checked here, as it may still change).
    fn ready(&self, text: &str) -> Option<usize> {
        if self.fence.is_none()
            && self.line_start > 0
            && !self.title_waits
            && partial_list_item(&text[self.line_start..])
        {
            return Some(self.line_start);
        }
        self.boundary
    }
}

/// The byte length and the column (tabs stop every four) of the spaces and tabs from `at`, starting at column `col`.
fn skip_indent(line: &str, at: usize, col: usize) -> (usize, usize) {
    let (mut i, mut col) = (at, col);
    for byte in line.as_bytes()[at..].iter() {
        match byte {
            b' ' => col += 1,
            b'\t' => col += 4 - col % 4,
            _ => break,
        }
        i += 1;
    }
    (i, col)
}

fn indent_of(line: &str) -> (usize, usize) {
    skip_indent(line, 0, 0)
}

/// A list marker at the start of `rest` (`-`, `*`, `+`, or one to nine digits and `.` or `)`): its byte length.
fn list_marker(rest: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    match bytes.first()? {
        b'-' | b'*' | b'+' => Some(1),
        b'0'..=b'9' => {
            let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
            (digits <= 9 && matches!(bytes.get(digits), Some(b'.' | b')'))).then_some(digits + 1)
        }
        _ => None,
    }
}

/// A complete line that starts a list item: a marker then a space or tab.
fn list_item_start(line: &str) -> bool {
    let (at, _) = indent_of(line);
    list_marker(&line[at..]).is_some_and(|len| matches!(line.as_bytes().get(at + len), Some(b' ' | b'\t')))
}

/// An incomplete line that already reads as a list item: a marker, a space, and some text.
fn partial_list_item(rest: &str) -> bool {
    let (at, _) = indent_of(rest);
    let Some(len) = list_marker(&rest[at..]) else {
        return false;
    };
    let after = &rest[at + len..];
    after.starts_with([' ', '\t'])
        && after
            .trim_start_matches([' ', '\t', '\r'])
            .starts_with(|c: char| !matches!(c, ' ' | '\t' | '\r'))
}

/// A code fence line: its indent's column, its marker's character and length, and whether it has nothing after the
/// marker. A backtick fence's info string has no backtick, so "```npm test``` runs" is inline code.
fn fence_of(line: &str) -> Option<(usize, u8, usize, bool)> {
    let (at, col) = indent_of(line);
    let rest = &line[at..];
    let marker = *rest.as_bytes().first()?;
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let len = rest.bytes().take_while(|b| *b == marker).count();
    if len < 3 {
        return None;
    }
    let after = &rest[len..];
    if marker == b'`' && after.contains('`') {
        return None;
    }
    Some((col, marker, len, after.is_empty()))
}

/// A fence opened after list markers ("- ```", "1. - ~~~"): its marker and its content's column.
fn list_item_fence(line: &str) -> Option<(u8, usize, usize)> {
    let (mut i, mut col) = indent_of(line);
    let mut matched = false;
    while let Some(len) = list_marker(&line[i..]) {
        let after_marker = col + len;
        (i, col) = skip_indent(line, i + len, after_marker);
        if col == after_marker || col - after_marker > 4 {
            return None;
        }
        matched = true;
    }
    if !matched {
        return None;
    }
    let rest = &line[i..];
    let (_, marker, len, _) = fence_of(rest).filter(|(indent, ..)| *indent == 0)?;
    Some((marker, len, col))
}

/// `#` to `######` then a space, a tab or the line's end, after `at`.
fn heading_at(line: &str, at: usize) -> bool {
    let rest = &line.as_bytes()[at..];
    let hashes = rest.iter().take_while(|b| **b == b'#').count();
    (1..=6).contains(&hashes) && matches!(rest.get(hashes), None | Some(b' ' | b'\t'))
}

/// An unindented heading: it ends the paragraph or list before it without a blank line.
fn top_level_heading(line: &str) -> bool {
    heading_at(line, 0)
}

/// A line that titles what follows: a heading (up to three spaces in), or a line that is all bold, with an optional
/// colon after it ("**Next steps:**", "**Next steps**:").
fn section_title(line: &str) -> bool {
    let spaces = line.bytes().take_while(|b| *b == b' ').count();
    if spaces > 3 {
        return false;
    }
    if heading_at(line, spaces) {
        return true;
    }
    let rest = &line[spaces..];
    let Some(inner) = rest.strip_prefix("**") else {
        return false;
    };
    let bold = |inner: &str| !inner.is_empty() && !inner.contains("**") && !inner.ends_with('*');
    inner.strip_suffix("**").is_some_and(bold) || inner.strip_suffix("**:").is_some_and(bold)
}

#[cfg(test)]
#[path = "reply_stream_tests.rs"]
mod tests;
