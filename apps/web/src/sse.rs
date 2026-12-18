//! Gateway's chat stream (server-sent events), decoded as `nexus-client`'s `sse.rs` and kit's `streamChatMessage` do:
//! blocks end at a blank line, a block's `data:` lines are joined, empty data and `[DONE]` are skipped, every other
//! block is one JSON chunk, and a chunk with `error` ends the stream.
//!
//! A copy for now: `nexus-client` does not build for wasm yet (README.md, "What is left"). Once its transport-free
//! modules move to a crate that does, this file goes and the app uses that one.

use serde_json::Value;

/// One decoded event.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A JSON chunk.
    Chunk(Value),
    /// Gateway's error, or an unreadable event. The stream ends here.
    Error(String),
}

/// Splits bytes into events as they arrive.
#[derive(Debug, Default)]
pub struct Decoder {
    buffer: Vec<u8>,
}

impl Decoder {
    /// Add bytes; answers the complete events among everything received so far.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Event> {
        // A server may end lines with CRLF: the blank line is then `\r\n\r\n`.
        self.buffer.extend(bytes.iter().copied().filter(|byte| *byte != b'\r'));
        let mut events = Vec::new();
        while let Some(at) = self.buffer.windows(2).position(|window| window == b"\n\n") {
            let block = String::from_utf8_lossy(&self.buffer[..at]).into_owned();
            self.buffer.drain(..at + 2);
            let data = block
                .split('\n')
                .filter_map(|line| line.strip_prefix("data:"))
                .map(str::trim_start)
                .collect::<Vec<_>>()
                .join("\n");
            if data.is_empty() || data == "[DONE]" {
                continue;
            }
            match serde_json::from_str::<Value>(&data) {
                Ok(chunk) => match chunk.get("error").filter(|error| !error.is_null()) {
                    Some(error) => {
                        let message = error
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("The answer failed");
                        events.push(Event::Error(message.to_string()));
                        return events;
                    }
                    None => events.push(Event::Chunk(chunk)),
                },
                Err(error) => {
                    events.push(Event::Error(format!(
                        "Nexus Gateway sent an unreadable event ({error})"
                    )));
                    return events;
                }
            }
        }
        events
    }
}

/// The text a chunk adds to the answer (`choices[0].delta.content`), when it adds any.
pub fn delta(chunk: &Value) -> Option<&str> {
    chunk
        .pointer("/choices/0/delta/content")
        .and_then(Value::as_str)
        .filter(|delta| !delta.is_empty())
}

/// The chat's new title, when a chunk carries the stored session (`nexus.session.title`).
pub fn session_title(chunk: &Value) -> Option<&str> {
    chunk.pointer("/nexus/session/title").and_then(Value::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn splits_blocks_across_pushes_and_skips_done() {
        let mut decoder = Decoder::default();
        assert!(
            decoder
                .push(b"data: {\"choices\":[{\"delta\":{\"content\":\"Hi\"}}]}")
                .is_empty()
        );
        let events = decoder.push(b"\n\ndata: [DONE]\n\n");
        assert_eq!(
            events,
            vec![Event::Chunk(json!({"choices": [{"delta": {"content": "Hi"}}]}))]
        );
        let Event::Chunk(chunk) = &events[0] else {
            unreachable!()
        };
        assert_eq!(delta(chunk), Some("Hi"));
    }

    #[test]
    fn an_error_chunk_ends_the_stream() {
        let mut decoder = Decoder::default();
        let events = decoder.push(b"data: {\"error\":{\"message\":\"no budget\"}}\n\ndata: {}\n\n");
        assert_eq!(events, vec![Event::Error("no budget".into())]);
    }

    #[test]
    fn reads_crlf_blocks() {
        let mut decoder = Decoder::default();
        let events = decoder.push(b"data: {\"nexus\":{\"session\":{\"title\":\"Plans\"}}}\r\n\r\n");
        let Event::Chunk(chunk) = &events[0] else {
            panic!("{events:?}")
        };
        assert_eq!(session_title(chunk), Some("Plans"));
    }
}
