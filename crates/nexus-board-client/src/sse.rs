//! Server-sent events, read as the WHATWG spec reads them: a blank line ends a block, its `data:` lines are joined
//! with `\n`, `event:` names it, `id:` moves the cursor, and comments (`: ping`) are skipped. Transport-free: feed it
//! bytes as they arrive, split anywhere.
// ponytail: LF and CRLF line ends only, not a lone CR; the board's server writes LF.

/// One block: an event, or a bare `id:` that only moves the cursor.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Frame {
    pub id: Option<String>,
    /// Empty for the spec's default, `message`.
    pub event: String,
    pub data: String,
}

#[derive(Debug, Default)]
pub(crate) struct Parser {
    line: Vec<u8>,
    frame: Frame,
    /// `data` lines seen in this block, each followed by `\n`.
    data: String,
}

impl Parser {
    /// Adds bytes; answers the blocks they complete, in order.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Frame> {
        let mut frames = Vec::new();
        for &byte in bytes {
            if byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            if self.line.last() == Some(&b'\r') {
                self.line.pop();
            }
            let line = String::from_utf8_lossy(&std::mem::take(&mut self.line)).into_owned();
            if line.is_empty() {
                let mut frame = std::mem::take(&mut self.frame);
                let data = std::mem::take(&mut self.data);
                // A block with no data dispatches no event, but its `id` still counts.
                if data.is_empty() && frame.id.is_none() {
                    continue;
                }
                frame.data = data.strip_suffix('\n').unwrap_or(&data).to_string();
                frames.push(frame);
                continue;
            }
            let (field, value) = match line.split_once(':') {
                Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
                None => (line.as_str(), ""),
            };
            match field {
                "data" => {
                    self.data.push_str(value);
                    self.data.push('\n');
                }
                "event" => self.frame.event = value.to_string(),
                "id" if !value.contains('\0') => self.frame.id = Some(value.to_string()),
                // A comment (empty field), `retry`, or a field the spec ignores.
                _ => {}
            }
        }
        frames
    }
}

#[cfg(test)]
#[path = "sse_tests.rs"]
mod tests;
