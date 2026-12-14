//! The "@", "#" and "/" words being typed in a composer: where the word at the caret starts, in bytes of its text.

/// The mention word the caret is in, in bytes of the composer's text: from the sign to the caret, and what follows the
/// sign.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MentionQuery {
    pub query: String,
    pub start: usize,
    pub end: usize,
}

/// Where the word the caret ends starts: after the last whitespace before it.
pub fn word_start(text: &str, end: usize) -> usize {
    text[..end]
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(ix, c)| ix + c.len_utf8())
}

pub fn clamp(text: &str, caret: usize) -> usize {
    let mut end = caret.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}
