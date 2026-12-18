//! Where vim's motions land, as byte offsets into the editor's text. A line ends at `\n`; a `\r` before it belongs
//! to the line break, not to the line.

/// `f`, `F`, `t` or `T` and its character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Find {
    pub back: bool,
    pub till: bool,
    pub ch: char,
}

/// `at`, moved back to a character boundary.
pub(super) fn floor(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

pub(super) fn char_at(text: &str, at: usize) -> Option<char> {
    text.get(at..)?.chars().next()
}

/// The offset after the character at `at`; the text's end at its end.
pub(super) fn next(text: &str, at: usize) -> usize {
    char_at(text, at).map_or(text.len(), |c| at + c.len_utf8())
}

pub(super) fn prev(text: &str, at: usize) -> usize {
    text[..at].chars().next_back().map_or(0, |c| at - c.len_utf8())
}

/// Past the character at `at`, and past a whole `\r\n`.
pub(super) fn next_unit(text: &str, at: usize) -> usize {
    if text[at..].starts_with("\r\n") {
        at + 2
    } else {
        next(text, at)
    }
}

/// Past the character at `at`, unless it is a line break: what an inclusive motion takes.
pub(super) fn through(text: &str, at: usize) -> usize {
    if at >= line_end(text, at) { at } else { next(text, at) }
}

/// The file's line break: `\r\n` when it uses them.
pub(super) fn eol(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

pub(super) fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |i| i + 1)
}

/// The end of the line's text, before its line break.
pub(super) fn line_end(text: &str, at: usize) -> usize {
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    text[..end].strip_suffix('\r').map_or(end, str::len)
}

/// The start of the next line; the text's end on the last line.
pub(super) fn next_line(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |i| at + i + 1)
}

/// The line's last character, where Normal mode's cursor stops; its start when the line is empty.
pub(super) fn last_char(text: &str, at: usize) -> usize {
    let (start, end) = (line_start(text, at), line_end(text, at));
    if end > start { prev(text, end) } else { start }
}

/// `at`, kept on a character as Normal mode's cursor is.
pub(super) fn normal(text: &str, at: usize) -> usize {
    at.min(last_char(text, at))
}

pub(super) fn first_non_blank(text: &str, at: usize) -> usize {
    let (start, end) = (line_start(text, at), line_end(text, at));
    text[start..end]
        .find(|c: char| c != ' ' && c != '\t')
        .map_or(end, |i| start + i)
}

/// The line's leading blanks.
pub(super) fn indent(text: &str, at: usize) -> &str {
    &text[line_start(text, at)..first_non_blank(text, at)]
}

/// The line `at` is on, from 0.
pub(super) fn line_of(text: &str, at: usize) -> usize {
    text.as_bytes()[..at].iter().filter(|&&b| b == b'\n').count()
}

pub(super) fn last_line(text: &str) -> usize {
    line_of(text, text.len())
}

/// The start of line `n`, from 0.
pub(super) fn nth_line(text: &str, n: usize) -> usize {
    match n {
        0 => 0,
        n => text.match_indices('\n').nth(n - 1).map_or(text.len(), |(i, _)| i + 1),
    }
}

/// Characters from the line's start to `at`.
pub(super) fn column(text: &str, at: usize) -> usize {
    text[line_start(text, at)..at].chars().count()
}

/// The offset at `column` on the line that starts at `start`, or its last character.
pub(super) fn at_column(text: &str, start: usize, column: usize) -> usize {
    let last = last_char(text, start);
    text[start..line_end(text, start)]
        .char_indices()
        .nth(column)
        .map_or(last, |(i, _)| (start + i).min(last))
}

/// 0: a blank. 1: a word character (any non-blank for a WORD). 2: punctuation.
fn class(c: char, big: bool) -> u8 {
    if c.is_whitespace() {
        0
    } else if big || c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

/// An empty line starts at `at`: vim counts it as a word.
fn empty_line(text: &str, at: usize) -> bool {
    line_start(text, at) == at && line_end(text, at) == at
}

/// `w`: the next word's start.
pub(super) fn word_start(text: &str, from: usize, big: bool) -> usize {
    let mut at = from;
    if let Some(kind) = char_at(text, at).map(|c| class(c, big)).filter(|&kind| kind != 0) {
        while char_at(text, at).is_some_and(|c| class(c, big) == kind) {
            at = next(text, at);
        }
    }
    while let Some(c) = char_at(text, at).filter(|c| c.is_whitespace()) {
        at = next(text, at);
        if c == '\n' && empty_line(text, at) {
            break;
        }
    }
    at
}

/// The last character of the word at `at`.
pub(super) fn word_tail(text: &str, mut at: usize, big: bool) -> usize {
    let Some(kind) = char_at(text, at).map(|c| class(c, big)) else {
        return at;
    };
    while char_at(text, next(text, at)).is_some_and(|c| class(c, big) == kind) {
        at = next(text, at);
    }
    at
}

/// `e`: the end of this word, or of the next when the cursor is already at an end.
pub(super) fn word_end(text: &str, from: usize, big: bool) -> usize {
    let mut at = next(text, from);
    while char_at(text, at).is_some_and(char::is_whitespace) {
        at = next(text, at);
    }
    if at >= text.len() {
        from
    } else {
        word_tail(text, at, big)
    }
}

/// `b`: the start of this word, or of the previous one.
pub(super) fn word_back(text: &str, from: usize, big: bool) -> usize {
    let mut at = from;
    loop {
        if at == 0 {
            return 0;
        }
        at = prev(text, at);
        if !char_at(text, at).is_some_and(char::is_whitespace) {
            break;
        }
        if empty_line(text, at) {
            return at;
        }
    }
    let kind = char_at(text, at).map(|c| class(c, big));
    while at > 0 && char_at(text, prev(text, at)).map(|c| class(c, big)) == kind {
        at = prev(text, at);
    }
    at
}

/// `f`, `F`, `t` and `T` on the cursor's line, `count` times. `again` (`;` and `,`) steps past the character a `t`
/// already stops at.
pub(super) fn find(text: &str, from: usize, find: Find, count: usize, again: bool) -> Option<usize> {
    let skip = find.till && again;
    if find.back {
        let start = line_start(text, from);
        let base = if skip { prev(text, from).max(start) } else { from };
        let (hit, _) = text[start..base].rmatch_indices(find.ch).nth(count - 1)?;
        let hit = start + hit;
        Some(if find.till { next(text, hit) } else { hit })
    } else {
        let end = line_end(text, from);
        let base = if skip { next(text, from) } else { from };
        let low = next(text, base).min(end);
        let (hit, _) = text[low..end].match_indices(find.ch).nth(count - 1)?;
        let hit = low + hit;
        Some(if find.till { prev(text, hit) } else { hit })
    }
}

/// `%`: the bracket that matches the first one at or after the cursor on its line.
pub(super) fn bracket(text: &str, from: usize) -> Option<usize> {
    let end = line_end(text, from);
    let (offset, c) = text[from..end].char_indices().find(|&(_, c)| "()[]{}".contains(c))?;
    let at = from + offset;
    let (open, close) = match c {
        '(' | ')' => ('(', ')'),
        '[' | ']' => ('[', ']'),
        _ => ('{', '}'),
    };
    let mut depth = 0usize;
    if c == open {
        for (i, ch) in text[at..].char_indices() {
            if ch == open {
                depth += 1;
            } else if ch == close {
                depth -= 1;
                if depth == 0 {
                    return Some(at + i);
                }
            }
        }
    } else {
        for (i, ch) in text[..next(text, at)].char_indices().rev() {
            if ch == close {
                depth += 1;
            } else if ch == open {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
        }
    }
    None
}
