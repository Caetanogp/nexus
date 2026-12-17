//! The side thread's own events, drawn with the session's rows (`nexus_desktop_composer::transcript`). What only the
//! side chat has is here: Rewind and Edit on a message, Bring back on the latest answer, and the tail (the sent
//! messages, the streamed answer, the now line and the welcome). Folds survive polling and tab switches.
use super::*;
use crate::palette::Palette;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use nexus_desktop_composer::transcript::{self, Message, MessageSlots, RowIds, RowState, TranscriptHost};
use nexus_desktop_composer::transcript_block::render_block;
use nexus_desktop_composer::{answer_footer, message_actions, message_editor, row_ids};
use nexus_desktop_sessions::now_line;
use nexus_desktop_side::file_chips::FileChips;
use nexus_workbench::event::SessionAgent;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

pub(super) use nexus_desktop_composer::transcript::{RowState as History, TranscriptList as HistoryList};

impl TranscriptHost for SideChat {
    type Files = FileChips;
    const IDS: RowIds = row_ids!("side");

    fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    fn state(&self) -> &RowState {
        &self.history
    }

    fn parts_mut(&mut self) -> (&[Block], &mut RowState, &mut HistoryList) {
        (&self.blocks, &mut self.history, &mut self.scroll)
    }

    fn list(&self) -> &HistoryList {
        &self.scroll
    }

    fn text(&self, ix: usize) -> Option<Entity<TextViewState>> {
        self.texts.get(&ix).cloned()
    }

    fn files(&self, palette: Palette) -> Option<FileChips> {
        self.files.clone().map(|files| files.in_palette(palette))
    }

    fn agent(&self, _ix: usize) -> SessionAgent {
        self.summary.agent
    }

    fn running(&self, _ix: usize) -> bool {
        self.summary.status.busy()
    }

    /// The editor in a message's place, which grows as the person types, with its attachments, whose chips and attach
    /// problem change its height too; and Rewind's confirmation under the message (`edit.rs`).
    fn extra(&self, ix: usize, cx: &App) -> u64 {
        let Block::User { seq, .. } = self.blocks[ix].inner() else {
            return 0;
        };
        let editor = self
            .editing
            .as_ref()
            .filter(|editing| editing.seq == *seq)
            .map(|editing| {
                let lines = editing.input.read(cx).value().lines().count();
                let held = &editing.attachments;
                let attachments = 2 * held.count() + usize::from(held.problem.is_some());
                (lines + usize::from(editing.error.is_some()), attachments)
            });
        let asking = self.rewinding.as_ref().is_some_and(|rewinding| rewinding.seq == *seq);
        let mut hasher = DefaultHasher::new();
        (editor, asking).hash(&mut hasher);
        hasher.finish()
    }

    /// Rewind and Edit, as on a session's message: Rewind waits for the agent, Edit does not (`action_now`).
    fn message_slots(&self, message: Message, p: Palette, cx: &mut Context<Self>) -> MessageSlots {
        let seq = message.seq;
        let editing = self.editing.as_ref().filter(|editing| editing.seq == seq);
        let asking = self.rewinding.as_ref().filter(|rewinding| rewinding.seq == seq);
        let running = self.summary.status.busy();
        let action = |id: &'static str, icon: Lucide, which: message_actions::MessageAction| {
            let (now, tip) = message_actions::action_now(which, running);
            answer_footer::hover_button((id, seq as u64), icon, tip, p).when(!now, |button| button.opacity(0.4))
        };
        let mut actions = Vec::new();
        if self.can_edit(message.linked, message.rewound) && editing.is_none() {
            actions.push(
                action(
                    "side-user-rewind",
                    Lucide::Undo2,
                    message_actions::MessageAction::Rewind,
                )
                .debug_selector(move || format!("side-rewind-{seq}"))
                .on_click(cx.listener(move |this, _, _, cx| this.ask_rewind(seq, cx)))
                .into_any_element(),
            );
            actions.push(
                action("side-user-edit", Lucide::Pencil, message_actions::MessageAction::Edit)
                    .debug_selector(move || format!("side-edit-message-{seq}"))
                    .on_click(cx.listener(move |this, _, window, cx| this.start_edit(seq, window, cx)))
                    .into_any_element(),
            );
        }
        MessageSlots {
            actions,
            editor: editing.map(|editing| self.render_editor(editing, p, cx).into_any_element()),
            under: asking.map(|rewinding| self.render_rewind_confirm(rewinding, p, cx).into_any_element()),
            receipt: None,
        }
    }

    /// The latest answer's actions stay, as the session's do; they carry Bring back.
    fn turn_action(&self, ix: usize, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        (self.bring_back_turn() == Some(ix)).then(|| self.bring_back_action(p, cx))
    }
}

impl SideChat {
    /// Bring the history's list up to date with the blocks, their folds and the tail.
    pub(super) fn sync_history(&mut self, palette: Palette, cx: &App) {
        self.edited_row = self.editing.as_ref().and_then(|editing| {
            self.blocks
                .iter()
                .position(|block| matches!(block.inner(), Block::User { seq, .. } if *seq == editing.seq))
        });
        let tail = {
            let mut hasher = DefaultHasher::new();
            (
                self.streamed.as_ref().map(|(text, _)| text.as_str()),
                self.echo_texts(),
                self.working_since.is_some(),
                self.is_empty() && self.echo.is_empty() && !self.summary.status.busy(),
                f32::from(self.dock_height.room()).to_bits(),
            )
                .hash(&mut hasher);
            hasher.finish()
        };
        transcript::sync(self, palette, tail, cx);
    }

    /// One item of the history's list: a block's row, or the tail after the last one.
    pub(super) fn history_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self
            .scroll
            .palette()
            .unwrap_or_else(|| Palette::for_choice(crate::palette::ThemeChoice::saved(), window.appearance()));
        let row = div().w_full().px(px(16.)).when(ix == 0, |row| row.pt(px(20.)));
        if let Some((place, version)) = self.scroll.row(ix).filter(|_| ix < self.blocks.len()) {
            // A row of an edited message's version not shown takes no room (`message_versions.rs`).
            if version.hidden {
                return div().w_full().into_any_element();
            }
            // What answered an earlier version shown read-only dims, unless it is a message that dims itself.
            let dim = version.dim && !matches!(self.blocks[ix].inner(), Block::User { rewound: true, .. });
            let place = place.clone();
            // A voice call's end-of-call card, as the session's transcript draws it (`voice.rs`).
            if let Block::Voice(summary) = &self.blocks[ix] {
                let card = nexus_desktop_voice::summary_card(ix, summary, p, window, cx);
                return row.when(dim, |row| row.opacity(0.5)).child(card).into_any_element();
            }
            // While a message is edited, the rows Send would replace dim under the editor's line.
            let replaced = self.edited_row.is_some_and(|edited| ix > edited);
            return row
                .when(replaced, |row| row.opacity(message_editor::REPLACED_OPACITY))
                .when(dim, |row| row.opacity(0.5))
                .child(transcript::item(self, ix, &place, p, cx))
                .into_any_element();
        }
        // A sent message shows at once, before a read brings its event (`echo.rs`).
        let mut tail = self.render_echo(p);
        if let Some((_, text)) = &self.streamed {
            tail.push(render_block(
                usize::MAX,
                &Block::Text(String::new()),
                Some(text.clone()),
                None,
                None,
                p,
                Arc::new(|href, _, _, cx| crate::external_link::open(href, cx)),
                self.files(p),
            ));
        }
        tail.extend(self.history_working(p));
        if self.is_empty() && self.echo.is_empty() && !self.summary.status.busy() {
            tail.push(self.render_welcome(p, cx).into_any_element());
        }
        row.when(!tail.is_empty(), |row| {
            row.child(v_flex().w_full().pt(px(14.)).gap(px(14.)).children(tail))
        })
        .child(div().h(self.dock_height.room() + px(20.)).flex_none())
        .into_any_element()
    }

    /// The now line, as the session's: what the side agent does, for how long, and "Esc to stop".
    pub(super) fn history_working(&self, p: Palette) -> Option<AnyElement> {
        let since = self.working_since?;
        let waiting = code::pending_approval(&self.blocks).is_some() || self.secret_id.is_some();
        let (now, verb, target) = now_line::now_line(
            None,
            waiting,
            now_line::now_doing(&self.blocks),
            now_line::thought_summary(&self.blocks),
        );
        Some(nexus_desktop_composer::transcript_lines::working_line(
            now,
            verb,
            target,
            since,
            !waiting,
            now_line::turn_seed("side-chat", &self.blocks),
            p,
        ))
    }
}
