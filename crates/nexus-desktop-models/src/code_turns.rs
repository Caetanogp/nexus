//! Rules a Code transcript's turns follow, shared by a session's view and a side chat's: which turn a row belongs to,
//! a turn's answer, and what an edit or a rewind asks for.

use crate::code_blocks::Block;

/// The turn a row belongs to: the seq of the turn's end at or after it, before the next message. None for a message,
/// or for a turn still running, which has no footer yet.
pub fn turn_of(blocks: &[Block], ix: usize) -> Option<i64> {
    blocks.get(ix..)?.iter().find_map(|block| match block {
        Block::User { .. } => Some(None),
        Block::Turn { seq, .. } => Some(Some(*seq)),
        _ => None,
    })?
}

/// The answer of the turn that ends at block `end`: its top-level text since the message it answers.
pub fn turn_answer(blocks: &[Block], end: usize) -> Option<String> {
    let start = blocks[..end.min(blocks.len())]
        .iter()
        .rposition(|block| matches!(block, Block::User { .. } | Block::Turn { .. }))
        .map_or(0, |at| at + 1);
    let texts: Vec<&str> = blocks[start..end.min(blocks.len())]
        .iter()
        .filter_map(|block| match block {
            Block::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    (!texts.is_empty()).then(|| texts.join("\n\n"))
}

/// What an edit asks the runner for, in order (`user-message.tsx`'s `rewind(true)`).
#[derive(Debug, Clone, PartialEq)]
pub enum EditCall {
    /// `wb_rewind_message`: the conversation goes back to before the message.
    Rewind { thread: String, seq: i64 },
    /// `wb_send`: the edited text goes as a new message.
    Send { thread: String, text: String },
}

/// The calls that send `text` and its `attachments` (how many) in place of message `seq`; none for an edit with neither.
pub fn edit_calls(thread: &str, seq: i64, text: &str, attachments: usize) -> Option<[EditCall; 2]> {
    if text.trim().is_empty() && attachments == 0 {
        return None;
    }
    Some([
        EditCall::Rewind {
            thread: thread.to_string(),
            seq,
        },
        EditCall::Send {
            thread: thread.to_string(),
            text: text.to_string(),
        },
    ])
}

/// The composer's text after a rewind puts the message back (`edit-prompt.ts`'s `withRestored`): what is already
/// typed stays first.
pub fn restored_draft(draft: &str, prompt: &str) -> String {
    nexus_desktop_core::chat_rewind::restored_text(draft, prompt)
}

#[cfg(test)]
#[path = "code_turns_tests.rs"]
mod tests;
