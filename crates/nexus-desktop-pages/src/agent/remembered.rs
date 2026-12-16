//! The remembered rows in the thread: under an answer, one quiet row per note Nexus kept from the conversation, as
//! "Remembered: Ana is my sister" and a link-styled Undo. A "Remembered" notice that carries its note shows only the
//! row. Undo forgets the note (`DELETE /agent/memory/notes/{id}`, as the Memory view does), and the row says
//! "Forgotten." When the call fails, the row says so and offers Try again. The readers and the words are
//! `nexus_desktop_core::agent_remembered`'s.
//!
//! The notes are read when the thread changes (`thread_links.rs`); where each Undo stands lives on the page, by note
//! id, so `render` only reads it.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::AgentPage;
use crate::assistant_views::call;
use crate::palette::Palette;
use nexus_desktop_core::agent_remembered::{self as words, Undo};
use nexus_desktop_models::agent::Call;

impl AgentPage {
    /// The remembered rows of one message, as the thread read them; None when it kept no note.
    pub(super) fn remembered_rows(&self, key: (usize, usize), palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let notes = &self.links.messages.get(&key)?.remembered;
        if notes.is_empty() {
            return None;
        }
        let rows = notes.iter().enumerate().map(|(n, note)| {
            let row = words::remembered_row(&note.text, self.undo_of(&note.id));
            let action = row.action.map(|action| {
                let id = note.id.clone();
                div()
                    .id(("agent-remembered-undo", (key.0 * 100 + key.1) * 10 + n))
                    .flex_none()
                    .underline()
                    .cursor_pointer()
                    .hover(|style| style.text_color(palette.strong))
                    .on_click(cx.listener(move |page, _, window, cx| page.undo_remembered(&id, window, cx)))
                    .child(action)
            });
            h_flex()
                .gap(px(8.))
                .child(div().min_w(px(0.)).child(row.text))
                .children(action)
        });
        Some(
            v_flex()
                .max_w(px(440.))
                .pl(px(4.))
                .gap(px(2.))
                .text_size(px(12.))
                .text_color(palette.muted)
                .children(rows),
        )
    }

    fn undo_of(&self, id: &str) -> Undo {
        self.undos.get(id).copied().unwrap_or_default()
    }

    /// Undo, or Try again: forget the note. Any success says "Forgotten.", whatever count it gives.
    pub fn undo_remembered(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.undo_of(id), Undo::Forgetting | Undo::Forgotten) {
            return;
        }
        let Some(made) = Call::forget(Some(id)) else {
            return;
        };
        self.undos.insert(id.to_string(), Undo::Forgetting);
        let note = id.to_string();
        let task = call(&self.ctx, made, window, cx, move |page, reply, _, _| {
            let undo = words::undone(reply.status);
            if undo == Undo::Failed {
                eprintln!(
                    "nexus-desktop-gpui: forgetting a remembered note failed with status {}",
                    reply.status
                );
            }
            page.undos.insert(note, undo);
        });
        // A Try again replaces the call that failed before.
        self._forgetting.insert(id.to_string(), task);
        cx.notify();
    }

    /// The remembered rows drawn now, for the view tests: each row's words, then its action.
    #[cfg(any(test, feature = "test-support"))]
    pub fn remembered_lines(&self) -> Vec<String> {
        let mut keys: Vec<_> = self.links.messages.keys().copied().collect();
        keys.sort();
        keys.iter()
            .flat_map(|key| &self.links.messages[key].remembered)
            .map(|note| {
                let row = words::remembered_row(&note.text, self.undo_of(&note.id));
                match row.action {
                    Some(action) => format!("{} · {action}", row.text),
                    None => row.text,
                }
            })
            .collect()
    }
}
