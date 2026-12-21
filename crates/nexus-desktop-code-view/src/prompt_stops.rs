//! The transcript's rows on the minimap (a message, or the start of an answer), and the prompts the session keys stop at,
//! which are the minimap's dots: the keys and the rail agree. The view answers the session keys' [`NavView`] here.

use gpui_kit::ListState;
use nexus_desktop_composer::tool_rows::tool_verb;
use nexus_desktop_sessions::code::Block;
use nexus_desktop_sessions::code_folds::hidden_tool;
use nexus_desktop_ui::minimap::{PREVIEW, Row, first_line};

use crate::nav::{CodeNav, NavView};
use crate::view::CodeView;

/// A Code session's minimap rows: one per message the person sent, one per linked session's message (not the
/// person's), and one per answer. An answer is the agent's turn,
/// from its first row (text, thinking, a tool, an approval) through its end line; its tick jumps to that first row.
/// Tool blocks get no tick of their own, and what takes no row (plumbing tools, queued messages, the plan) none at
/// all. The tail (the streamed answer, the working line, a start that failed) is not a block, so it gets none either.
pub fn minimap_rows(blocks: &[Block]) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut answering = false;
    for (item, block) in blocks.iter().enumerate() {
        match block {
            Block::User { from: None, .. } => {
                rows.push(Row { item, user: true });
                answering = false;
            }
            // Another session's message (`from`): a tick of its own, never the person's dot nor a prompt stop.
            Block::User { .. } => {
                rows.push(Row { item, user: false });
                answering = false;
            }
            Block::Tool { name, .. } if hidden_tool(name) => {}
            Block::Setup(_) | Block::Queued { .. } | Block::Plan(_) | Block::Inbox(_) => {}
            _ => {
                if !answering {
                    rows.push(Row { item, user: false });
                }
                // A turn's end closes its answer: what comes after it starts another.
                answering = !matches!(block, Block::Turn { .. });
            }
        }
    }
    rows
}

/// The minimap's rows in a sub-agent's view: each message from the lead, and each run of the agent's answer after it.
pub fn focused_minimap_rows(view: &CodeView) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut answering = false;
    for (item, block) in view.blocks.iter().enumerate() {
        if view.place_in_view(block).is_none() {
            continue;
        }
        match block.inner() {
            Block::Agent(_) | Block::User { .. } if view.focus_edge(block) => {
                rows.push(Row { item, user: true });
                answering = false;
            }
            Block::Tool { name, .. } if hidden_tool(name) => {}
            _ => {
                if !answering {
                    rows.push(Row { item, user: false });
                }
                answering = true;
            }
        }
    }
    rows
}

/// The prompts the keys stop at, as list items in order: the minimap's dots, the person's own messages (in a
/// sub-agent's view, the lead's messages to it). A message's version not shown takes no room, so it is no stop.
pub fn prompt_stops(view: &CodeView) -> Vec<usize> {
    let rows = match view.focus {
        Some(_) => focused_minimap_rows(view),
        None => minimap_rows(&view.blocks),
    };
    rows.into_iter()
        .filter(|row| row.user && !view.versions.row(row.item).hidden)
        .map(|row| row.item)
        .collect()
}

impl NavView for CodeView {
    fn nav(&mut self) -> &mut CodeNav {
        &mut self.nav
    }

    fn list(&self) -> &ListState {
        &self.list
    }

    fn prompt_stops(&self) -> Vec<usize> {
        prompt_stops(self)
    }

    fn more(&self) -> bool {
        self.more
    }

    fn start(&self) -> Option<i64> {
        self.start
    }

    fn reading(&self) -> bool {
        self.reading.is_some()
    }

    fn asked_before(&mut self) -> &mut Option<i64> {
        &mut self.asked_before
    }

    fn caught_up(&mut self) {
        self.scrollback.caught_up();
    }
}

/// A minimap row's label and first line: the message's, or the answer's first text, else its first tool's.
pub fn minimap_preview(blocks: &[Block], rows: &[Row], row: usize) -> (&'static str, String) {
    let start = rows[row].item;
    let end = rows.get(row + 1).map_or(blocks.len(), |next| next.item);
    let preview = |text: &str| first_line(text, PREVIEW);
    if let Some(Block::User { text, images, from, .. }) = blocks.get(start) {
        let line = preview(text);
        let line = match line.is_empty() {
            false => line,
            true if *images > 0 => "Attachment".into(),
            true => "No text".into(),
        };
        // A linked session wrote it: it never reads as the person's (`session_message.rs`).
        return (if from.is_some() { "Session" } else { "You" }, line);
    }
    let answer = &blocks[start..end.min(blocks.len())];
    let text = answer.iter().find_map(|block| match block {
        Block::Text(markdown) => Some(preview(markdown)).filter(|line| !line.is_empty()),
        _ => None,
    });
    let tool = || {
        answer.iter().find_map(|block| match block {
            // A path or a command, as written: Markdown's marks are its own characters here.
            Block::Tool { name, summary, .. } if !hidden_tool(name) => {
                let line = format!("{} {}", tool_verb(name), summary.lines().next().unwrap_or("").trim());
                Some(match line.chars().count() > PREVIEW {
                    true => format!("{}…", line.chars().take(PREVIEW - 1).collect::<String>().trim_end()),
                    false => line,
                })
            }
            _ => None,
        })
    };
    ("Answer", text.or_else(tool).unwrap_or_else(|| "No text".into()))
}

/// A row's label and first line in a sub-agent's view: the lead's message, or its answer's, read from what shows.
pub fn focused_minimap_preview(view: &CodeView, rows: &[Row], row: usize) -> (&'static str, String) {
    let start = rows[row].item;
    let end = rows.get(row + 1).map_or(view.blocks.len(), |next| next.item);
    let shown: Vec<Block> = view.blocks[start..end.min(view.blocks.len())]
        .iter()
        .filter(|block| view.place_in_view(block).is_some())
        .map(|block| block.inner().clone())
        .collect();
    if rows[row].user {
        let text = shown
            .first()
            .and_then(|block| crate::find::focused_text(block, Some(0)))
            .unwrap_or_default();
        return ("Lead", first_line(text, PREVIEW));
    }
    minimap_preview(&shown, &[Row { item: 0, user: false }], 0)
}
