//! Treat the server's edits as coordinates in a single immutable buffer.

use std::ops::Range;

use gpui_kit::component::input::{Rope, RopeExt as _};
use lsp_types::{Position, TextEdit};
use serde_json::Value;

#[derive(Debug)]
pub(crate) struct Patch {
    text: String,
    formatted: Rope,
    changes: Vec<(Range<usize>, Range<usize>)>,
}

impl Patch {
    pub(crate) fn read(source: &Rope, value: Value) -> Result<Option<Self>, ()> {
        if value.is_null() {
            return Ok(None);
        }
        let edits: Vec<TextEdit> = serde_json::from_value(value).map_err(|_| ())?;
        Self::prepare(source, edits)
    }

    fn prepare(source: &Rope, changes: Vec<TextEdit>) -> Result<Option<Self>, ()> {
        if changes.is_empty() {
            return Ok(None);
        }
        let mut edits = changes
            .into_iter()
            .map(|edit| {
                let start = super::text::server_offset(source, edit.range.start).ok_or(())?;
                let end = super::text::server_offset(source, edit.range.end).ok_or(())?;
                if start > end {
                    return Err(());
                }
                Ok((start..end, edit.new_text))
            })
            .collect::<Result<Vec<_>, _>>()?;
        // Stable ordering preserves the server's insertion order at each position.
        edits.sort_by_key(|(range, _)| (range.start, range.end));

        let mut text = String::with_capacity(source.len());
        let mut changes = Vec::with_capacity(edits.len());
        let mut old_end = 0;
        for (range, insertion) in edits {
            if range.start < old_end {
                return Err(());
            }
            append_slice(&mut text, source, old_end..range.start);
            let new_start = text.len();
            text.push_str(&insertion);
            old_end = range.end;
            changes.push((range, new_start..text.len()));
        }
        append_slice(&mut text, source, old_end..source.len());

        if source == text.as_str() {
            return Ok(None);
        }
        Ok(Some(Self {
            formatted: Rope::from(text.as_str()),
            text,
            changes,
        }))
    }

    #[cfg(test)]
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn into_text(self) -> String {
        self.text
    }

    /// Track the active selection across insertions and use its relative position
    /// when a formatter returns a replacement that contains the caret.
    pub(crate) fn selection(&self, source: &Rope, range: Range<usize>) -> Range<usize> {
        let start = self.map_offset(source, range.start);
        let end = self.map_offset(source, range.end);
        start..end.max(start)
    }

    fn map_offset(&self, source: &Rope, offset: usize) -> usize {
        let next = self.changes.partition_point(|(old, _)| old.end <= offset);
        if let Some((old, new)) = self.changes.get(next).filter(|(old, _)| old.start <= offset) {
            let origin = source.offset_to_position(old.start);
            let position = source.offset_to_position(offset);
            let target = self.formatted.offset_to_position(new.start);
            let rows = position.line.saturating_sub(origin.line);
            let column = if rows == 0 {
                target.character + position.character.saturating_sub(origin.character)
            } else {
                position.character
            };
            let row = target.line + rows;
            if row as usize >= self.formatted.lines_len() {
                return new.end;
            }
            return self
                .formatted
                .position_to_offset(&Position::new(row, column))
                .clamp(new.start, new.end);
        }
        if next == 0 {
            return offset;
        }
        let (old, new) = &self.changes[next - 1];
        new.end + offset - old.end
    }
}

fn append_slice(output: &mut String, source: &Rope, range: Range<usize>) {
    for chunk in source.slice(range).chunks() {
        output.push_str(chunk);
    }
}

#[cfg(test)]
#[path = "formatting_tests.rs"]
mod tests;
