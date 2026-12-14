use gpui_kit::component::input::{Rope, RopeExt as _};
use lsp_types::{Position, Range, TextDocumentContentChangeEvent};

/// LSP counts UTF-16 code units. The editor component counts Unicode scalars in a line.
pub(crate) fn server_position(text: &Rope, offset: usize) -> Position {
    let point = text.offset_to_point(offset);
    let line = text.slice(line_content(text, point.row));
    let units = line.byte_to_utf16_idx(point.column.min(line.len()));
    Position::new(point.row as u32, units as u32)
}

pub(crate) fn editor_position(text: &Rope, position: Position) -> Option<Position> {
    let row = position.line as usize;
    if row >= text.lines_len() {
        return None;
    }
    let line = text.slice(line_content(text, row));
    let byte = line.utf16_to_byte_idx((position.character as usize).min(line.len_utf16()));
    Some(Position::new(position.line, line.byte_to_char_idx(byte) as u32))
}

/// Mutating edits reject positions outside the line or inside a surrogate pair.
pub(super) fn server_offset(text: &Rope, position: Position) -> Option<usize> {
    let row = position.line as usize;
    if row >= text.lines_len() {
        return None;
    }
    let range = line_content(text, row);
    let line = text.slice(range.clone());
    let units = position.character as usize;
    if units > line.len_utf16() {
        return None;
    }
    let byte = line.utf16_to_byte_idx(units);
    (line.byte_to_utf16_idx(byte) == units).then_some(range.start + byte)
}

fn line_content(text: &Rope, row: usize) -> std::ops::Range<usize> {
    let start = text.line_start_offset(row);
    let end = text.line_end_offset(row);
    let trailing_cr = end > start && text.get_byte(end - 1) == Some(b'\r');
    start..end - usize::from(trailing_cr)
}

pub(crate) fn editor_range(text: &Rope, range: Range) -> Option<Range> {
    let start = editor_position(text, range.start)?;
    let end = editor_position(text, range.end)?;
    (start <= end).then(|| Range::new(start, end))
}

pub(super) fn incremental_change(old: &Rope, new: &Rope) -> TextDocumentContentChangeEvent {
    let mut prefix = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).count();
    if splits_crlf(old, prefix) || splits_crlf(new, prefix) {
        prefix -= 1;
    }
    let mut old_end = old.chars_at(old.len());
    let mut new_end = new.chars_at(new.len());
    let mut suffix = 0;
    while suffix < old.len_chars().min(new.len_chars()) - prefix && old_end.prev() == new_end.prev() {
        suffix += 1;
    }
    if splits_crlf(old, old.len_chars() - suffix) || splits_crlf(new, new.len_chars() - suffix) {
        suffix -= 1;
    }
    let start = server_position(old, old.char_to_byte_idx(prefix));
    let end = server_position(old, old.char_to_byte_idx(old.len_chars() - suffix));
    let new_start = new.char_to_byte_idx(prefix);
    let new_end = new.char_to_byte_idx(new.len_chars() - suffix);
    TextDocumentContentChangeEvent {
        range: Some(Range::new(start, end)),
        range_length: None,
        text: new.slice(new_start..new_end).to_string(),
    }
}

fn splits_crlf(text: &Rope, offset: usize) -> bool {
    let byte = text.char_to_byte_idx(offset);
    byte > 0 && text.get_byte(byte - 1) == Some(b'\r') && text.get_byte(byte) == Some(b'\n')
}
