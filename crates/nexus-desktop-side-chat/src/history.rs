//! The side thread's own events, drawn as the session transcript draws them (`code_view.rs`, `code_folds.rs`): fold
//! heads and rails, thoughts, tool rows, answers, messages and turn footers. Folds survive polling and tab switches.
use super::*;
use crate::palette::Palette;
use crate::ui::buttons::glyph;
use crate::ui::fold_rows::{self, INDENT};
use crate::ui::format;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use nexus_desktop_composer::status_marks::agent_mark;
use nexus_desktop_composer::transcript_block::render_block;
use nexus_desktop_composer::{
    answer_footer, message_actions, message_editor, message_versions, tool_input, user_message,
};
use nexus_desktop_sessions::code_folds::hidden_tool;
use nexus_desktop_sessions::code_folds::{self, Head, Key, Place};
use nexus_desktop_sessions::now_line;
use nexus_workbench::tool_rows;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct History {
    pub folds: HashMap<Key, bool>,
    pub all_folds: HashSet<i64>,
    pub(super) open: HashSet<String>,
    pub(super) all_output: HashSet<String>,
    /// The turn under the pointer (the row it is over, and its end's seq) and the message: their actions show. The
    /// row tells a row's leave apart from the next row's enter in the same turn.
    pub(super) hovered_turn: Option<(usize, i64)>,
    pub(super) hovered_message: Option<i64>,
    /// What Copy last copied: a message's seq, or a turn's as `-seq - 1`.
    pub(super) copied: Option<i64>,
    /// Each hover footer's fade, keyed as `copied` is: the session's footer motion (`message_actions.rs`).
    footers: std::cell::RefCell<HashMap<i64, message_actions::Motion>>,
    /// The row of the message being edited: the rows after it are what Send replaces, and dim (`edit.rs`).
    edited_row: Option<usize>,
    /// The edited messages' versions and which one shows (`message_versions.rs`): ‹ 2 / 2 › on the message.
    pub(super) versions: message_versions::Versions,
}

/// The side transcript as a list that lays out only the rows near the screen (`code_view.rs`'s `transcript_list`): one
/// item per block, then the tail (the streamed answer, the now line, the welcome and the dock's room). It follows the
/// end while the end shows.
pub(super) struct HistoryList {
    pub(super) list: ListState,
    /// The blocks and rows the list was last measured for: only the rows that changed are measured again.
    blocks: Vec<Block>,
    places: Vec<Row>,
    /// The rows a card or fold just showed or hid, easing in or out.
    moving: code_folds::Moving,
    tail: u64,
    palette: Option<Palette>,
}

/// How a block's row draws: its place in its run of work, what the person opened in it, and whether its answer's text
/// view is made yet.
#[derive(Clone, PartialEq)]
struct Row {
    place: Place,
    open: (bool, bool),
    text: bool,
    /// The lines in the editor that rewrites this row's message, which grows as the person types (`edit.rs`), and its
    /// attachments, whose chips and attach problem change its height too.
    editor: Option<(usize, usize)>,
    /// Its place among an edited message's versions: hidden, dimmed, or a message with the switcher.
    version: message_versions::Row,
}

impl HistoryList {
    pub(super) fn new() -> Self {
        let list = ListState::new(1, ListAlignment::Top, px(800.));
        list.set_follow_mode(FollowMode::Tail);
        Self {
            list,
            blocks: Vec::new(),
            places: Vec::new(),
            moving: Default::default(),
            tail: 0,
            palette: None,
        }
    }

    /// Whether the reader is at the end: a new row then scrolls into view.
    pub(super) fn at_end(&self) -> bool {
        self.list.is_following_tail()
    }

    pub(super) fn to_end(&self) {
        self.list.set_follow_mode(FollowMode::Tail);
    }

    fn sync(&mut self, blocks: &[Block], places: Vec<Row>, tail: u64) {
        let (old_len, new_len) = (self.blocks.len(), blocks.len());
        let same = |old: usize, new: usize| self.blocks[old] == blocks[new] && self.places[old] == places[new];
        let prefix = (0..old_len.min(new_len)).take_while(|&ix| same(ix, ix)).count();
        let suffix = (1..=(old_len - prefix).min(new_len - prefix))
            .take_while(|&back| same(old_len - back, new_len - back))
            .count();
        let rows_changed = prefix + suffix < old_len.max(new_len);
        if rows_changed {
            let (old_end, new_end) = (old_len - suffix, new_len - suffix);
            let in_place = (old_end - prefix).min(new_end - prefix);
            self.list.remeasure_items(prefix..prefix + in_place);
            self.list
                .splice(prefix + in_place..old_end, new_end - prefix - in_place);
            let old: Vec<Place> = self.places.iter().map(|row| row.place.clone()).collect();
            let new: Vec<Place> = places.iter().map(|row| row.place.clone()).collect();
            let old_starts: Vec<i64> = (0..old.len() as i64).collect();
            let new_starts: Vec<i64> = (0..new.len() as i64).collect();
            let old_keys = code_folds::fold_keys(&self.blocks, &old_starts);
            let new_keys = code_folds::fold_keys(blocks, &new_starts);
            self.moving.note(&old_keys, &old, &new_keys, &new);
            self.blocks = blocks.to_vec();
            self.places = places;
        }
        // The tail is one item after the rows: it is measured again whenever anything changed.
        if rows_changed || tail != self.tail {
            self.list.remeasure_items(blocks.len()..blocks.len() + 1);
            self.tail = tail;
        }
    }
}

impl SideChat {
    /// Bring the history's list up to date with the blocks, their folds and the tail.
    pub(super) fn sync_history(&mut self, palette: Palette, cx: &App) {
        let editor = self.editing.as_ref().map(|editing| {
            let lines = editing.input.read(cx).value().lines().count();
            let held = &editing.attachments;
            let attachments = 2 * held.count() + usize::from(held.problem.is_some());
            (editing.seq, (lines + usize::from(editing.error.is_some()), attachments))
        });
        self.history.edited_row = editor.and_then(|(seq, _)| {
            self.blocks
                .iter()
                .position(|block| matches!(block.inner(), Block::User { seq: at, .. } if *at == seq))
        });
        // A row whose version look changed differs from the one measured, so the list measures it again.
        self.history.versions.relayout(&self.blocks);
        let keys: Vec<i64> = (0..self.blocks.len() as i64).collect();
        let places = code_folds::layout(&self.blocks, &keys, &self.history.folds, &self.history.all_folds)
            .into_iter()
            .enumerate()
            .map(|(ix, place)| Row {
                place,
                open: self.row_open(ix),
                text: self.texts.contains_key(&ix),
                editor: editor.and_then(|(seq, lines)| {
                    matches!(self.blocks[ix].inner(), Block::User { seq: at, .. } if *at == seq).then_some(lines)
                }),
                version: self.history.versions.row(ix),
            })
            .collect();
        let tail = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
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
        self.scroll.palette = Some(palette);
        self.scroll.sync(&self.blocks, places, tail);
    }

    /// One item of the history's list: a block's row, or the tail after the last one.
    pub(super) fn history_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self
            .scroll
            .palette
            .unwrap_or_else(|| Palette::for_choice(crate::palette::ThemeChoice::saved(), window.appearance()));
        let row = div().w_full().px(px(16.)).when(ix == 0, |row| row.pt(px(20.)));
        if let Some(Row { place, version, .. }) = self.scroll.places.get(ix).filter(|_| ix < self.blocks.len()) {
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
            let replaced = self.history.edited_row.is_some_and(|edited| ix > edited);
            return row
                .when(replaced, |row| row.opacity(message_editor::REPLACED_OPACITY))
                .when(dim, |row| row.opacity(0.5))
                .child(self.history_item(ix, &place, p, cx))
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
                self.files.clone().map(|files| files.in_palette(p)),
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

    /// What the person opened in row `ix` (a thought, a tool's input or its whole output): it changes the row's height.
    fn row_open(&self, ix: usize) -> (bool, bool) {
        match self.blocks[ix].inner() {
            Block::Thinking(..) => (self.history.open.contains(&format!("thought-{ix}")), false),
            Block::Tool { call, .. } => (
                self.history.open.contains(&call.id),
                self.history.all_output.contains(&call.id),
            ),
            // The editor in its place, or Rewind's confirmation under it (`edit.rs`).
            Block::User { seq, .. } => (
                self.editing.as_ref().is_some_and(|editing| editing.seq == *seq),
                self.rewinding.as_ref().is_some_and(|rewinding| rewinding.seq == *seq),
            ),
            _ => (false, false),
        }
    }

    fn history_head(
        &self,
        kind: &'static str,
        head: &Head,
        depth: u8,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (key, open) = (head.key, head.open);
        let anchor = key.anchor();
        code_folds::head_row(kind, head, depth, p)
            .debug_selector(move || format!("{kind}-{anchor}"))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.history.folds.insert(key, !open);
                cx.notify();
            }))
            .into_any_element()
    }

    /// What block `ix` draws above its own row: its card's header, "Show N earlier steps", its fold's row.
    pub(super) fn history_lead(&self, place: &Place, p: Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut lead = Vec::new();
        if let Some(head) = &place.header {
            lead.push(self.history_head("side-work", head, 0, p, cx));
        }
        if let Some((key, steps)) = place.earlier {
            lead.push(
                fold_rows::earlier_row("side-earlier", key, steps, p)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.history.all_folds.insert(key);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        if let Some(head) = &place.fold {
            lead.push(self.history_head("side-fold", head, 1, p, cx));
        }
        lead
    }

    fn copy(&mut self, key: i64, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.history.copied = Some(key);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1500)).await;
            let _ = this.update(cx, |this, cx| {
                if this.history.copied == Some(key) {
                    this.history.copied = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// One row of the side transcript, in the session's column: its lead, then the block unless its fold is closed.
    pub(super) fn history_item(&self, ix: usize, place: &Place, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let block = &self.blocks[ix];
        if let Block::Tool { name, .. } = block.inner()
            && hidden_tool(name)
        {
            return div().into_any_element();
        }
        if matches!(block.inner(), Block::Queued { .. }) {
            return div().into_any_element();
        }
        let lead = self.history_lead(place, p, cx);
        let lead = (!lead.is_empty()).then(|| v_flex().w_full().pt(px(if ix == 0 { 0. } else { 14. })).children(lead));
        // A row in a card or fold eases open and closed, as the session's do (`code_view.rs`).
        let moving = self.scroll.moving.depth(ix as i64);
        let in_fold = place.hidden || place.depth > 0 || moving.is_some();
        let fold_id = ("side-fold-row", ix);
        // Every row of a turn, a closed fold's header row among them, shows the turn's hover footer, as the
        // session's rows do (`code_view.rs`).
        let turn = crate::models::code_turns::turn_of(&self.blocks, ix);
        let track_turn = |row: Stateful<Div>, cx: &mut Context<Self>| {
            row.when_some(turn, |row, seq| {
                row.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered {
                        this.history.hovered_turn = Some((ix, seq));
                    } else if this.history.hovered_turn.is_some_and(|(row, _)| row == ix) {
                        this.history.hovered_turn = None;
                    }
                    cx.notify();
                }))
            })
        };
        if place.hidden && moving.is_none() {
            return track_turn(div().id(("side-row", ix)).w_full(), cx)
                .children(lead)
                .child(crate::motion::reveal(fold_id, false, None))
                .into_any_element();
        }
        let fold_depth = place.depth.max(moving.unwrap_or(0));
        let first = ix == 0 && lead.is_none();
        let rail = fold_depth > 0;
        let agent_depth = block.path().len();
        let top = px(match (lead.is_some(), first) {
            (true, _) => 4.,
            (false, true) => 0.,
            (false, false) if rail => 0.,
            (false, false) if agent_depth > 0 => 4.,
            (false, false) => 14.,
        });
        let column = if rail {
            let depth = agent_depth + usize::from(fold_depth) - 1;
            v_flex()
                .ml(px(INDENT * depth as f32 + 7.))
                .pl(px(14.))
                .border_l_1()
                .border_color(p.border)
        } else {
            v_flex().w_full().pl(px(INDENT * agent_depth as f32))
        };
        let top = match block.inner() {
            Block::Turn { .. } if !first => px(4.),
            Block::User { .. } if !first => px(14.),
            _ => top,
        };
        let body = column.pt(top).child(self.history_block(ix, block.inner(), p, cx));
        let body = if in_fold {
            crate::motion::reveal(fold_id, !place.hidden, Some(body.into_any_element())).into_any_element()
        } else {
            body.into_any_element()
        };
        track_turn(div().id(("side-row", ix)).w_full(), cx)
            .children(lead)
            .child(body)
            .into_any_element()
    }

    pub(super) fn history_block(&self, ix: usize, block: &Block, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        match block {
            Block::Text(_) => {
                let link: crate::ui::external_link::LinkHandler =
                    Arc::new(|href, _, _, cx| crate::external_link::open(href, cx));
                let files = self.files.clone().map(|files| files.in_palette(p));
                render_block(ix, block, self.texts.get(&ix).cloned(), None, None, p, link, files)
            }
            Block::User {
                seq,
                at,
                text,
                from,
                rewound,
                ..
            } => self.history_user(
                *seq,
                *at,
                text,
                from.is_some(),
                *rewound,
                self.history.versions.row(ix),
                p,
                cx,
            ),
            Block::Thinking(text, ms) => {
                let key = format!("thought-{ix}");
                let open = self.history.open.contains(&key);
                v_flex()
                    .w_full()
                    .child(
                        fold_rows::thought_head("side-thought", ix as u64, *ms, open, p).on_click(cx.listener(
                            move |this, _, _, cx| {
                                if !this.history.open.remove(&key) {
                                    this.history.open.insert(key.clone());
                                }
                                cx.notify();
                            },
                        )),
                    )
                    .child(crate::motion::reveal(
                        ("side-thought-body", ix),
                        open,
                        Some(fold_rows::thought_body(text, p).into_any_element()),
                    ))
                    .into_any_element()
            }
            Block::Tool {
                name,
                summary,
                call,
                error: Some(error),
                ..
            } => self.history_failed_tool(ix, name, summary, &call.id, error, p, cx),
            Block::Tool {
                name, summary, call, ..
            } => self.history_tool(ix, name, summary, call, p, cx),
            Block::Turn {
                seq,
                status,
                duration_ms,
                cost_usd,
                tokens,
                model,
                agent,
                ..
            } => self.history_turn(
                ix,
                *seq,
                *status,
                *duration_ms,
                *cost_usd,
                *tokens,
                model.as_deref(),
                agent.unwrap_or(self.summary.agent),
                p,
                cx,
            ),
            Block::Agent(agent) => h_flex()
                .w_full()
                .min_h(px(28.))
                .gap(px(8.))
                .text_size(px(13.))
                .child(agent_mark(ix, agent.status, p))
                .child(
                    div()
                        .flex_none()
                        .text_color(p.foreground)
                        .child(if agent.title.is_empty() {
                            "Sub-agent".to_string()
                        } else {
                            agent.title.clone()
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_color(p.faint)
                        .child(agent.aside().unwrap_or_default().to_string()),
                )
                .into_any_element(),
            Block::AgentEnd(end) => div()
                .text_size(px(13.))
                .text_color(p.muted)
                .children(end.outcome.clone())
                .into_any_element(),
            Block::Plan(todos) => v_flex()
                .gap(px(4.))
                .text_size(px(13.))
                .children(todos.iter().map(|todo| {
                    h_flex()
                        .gap(px(8.))
                        .child(glyph(
                            if todo.status == code::TodoStatus::Completed {
                                Lucide::SquareCheck
                            } else {
                                Lucide::Square
                            },
                            p.faint,
                        ))
                        .child(todo.content.clone())
                }))
                .into_any_element(),
            Block::Page { title, page_id, .. } => div()
                .p(px(12.))
                .rounded(px(12.))
                .bg(p.raised)
                .child(title.clone().unwrap_or_else(|| page_id.clone()))
                .into_any_element(),
            block => render_block(
                ix,
                block,
                None,
                None,
                None,
                p,
                Arc::new(|href, _, _, cx| crate::external_link::open(href, cx)),
                None::<crate::side::file_chips::FileChips>,
            ),
        }
    }

    /// A message, as the session's: the bubble at the right, its time under it, and Copy on hover.
    #[allow(clippy::too_many_arguments)]
    fn history_user(
        &self,
        seq: i64,
        at: i64,
        text: &str,
        linked: bool,
        rewound: bool,
        version: message_versions::Row,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let copied = self.history.copied == Some(seq);
        let editing = self.editing.as_ref().filter(|editing| editing.seq == seq);
        let asking = self.rewinding.as_ref().filter(|rewinding| rewinding.seq == seq);
        let keep = copied || asking.is_some();
        let shown = keep || self.history.hovered_message == Some(seq);
        let frame = self.footer_frame(seq, shown, cx);
        // Rewind and Edit, as on a session's message: Rewind waits for the agent, Edit does not (`action_now`).
        let running = self.summary.status.busy();
        let actionable = self.can_edit(linked, rewound) && editing.is_none();
        let action = |id: &'static str, icon: Lucide, which: message_actions::MessageAction| {
            let (now, tip) = message_actions::action_now(which, running);
            answer_footer::hover_button((id, seq as u64), icon, tip, p).when(!now, |button| button.opacity(0.4))
        };
        let rewind = actionable.then(|| {
            action(
                "side-user-rewind",
                Lucide::Undo2,
                message_actions::MessageAction::Rewind,
            )
            .debug_selector(move || format!("side-rewind-{seq}"))
            .on_click(cx.listener(move |this, _, _, cx| this.ask_rewind(seq, cx)))
        });
        let edit = actionable.then(|| {
            action("side-user-edit", Lucide::Pencil, message_actions::MessageAction::Edit)
                .debug_selector(move || format!("side-edit-message-{seq}"))
                .on_click(cx.listener(move |this, _, window, cx| this.start_edit(seq, window, cx)))
        });
        let copy = {
            let text = text.to_string();
            answer_footer::hover_button(
                ("side-user-copy", seq as u64),
                if copied { Lucide::Check } else { Lucide::Copy },
                if copied { "Copied" } else { "Copy your message" },
                p,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.copy(seq, text.clone(), cx)))
        };
        let time = (at > 0).then(|| {
            let exact: SharedString = code::message_time_exact(at).into();
            let time = div()
                .id(("side-user-time", seq as u64))
                .text_size(px(12.))
                .text_color(p.faint)
                .whitespace_nowrap()
                .tooltip(move |window, cx| Tooltip::new(exact.clone()).build(window, cx))
                .child(code::message_time(at, code::now_ms()));
            message_actions::fade("side-user-time-fade", time, frame)
        });
        let count = 1 + usize::from(rewind.is_some()) + usize::from(edit.is_some());
        let actions = h_flex().gap(px(2.)).children(rewind).children(edit).child(copy);
        // An edited message's ‹ 2 / 2 ›, always shown, at the footer's left; under an earlier version, its note.
        let pick = |key: i64, to: Option<i64>| -> message_versions::Pick {
            Box::new(cx.listener(move |this, _, _, cx| this.show_version(key, to, cx)))
        };
        let switcher = version
            .switch
            .filter(|_| editing.is_none())
            .map(|switch| message_versions::switcher("side", seq, switch, p, |to| pick(switch.key, Some(to))));
        let earlier_note = version
            .switch
            .filter(|_| version.earlier)
            .map(|switch| message_versions::earlier_note("side-version-back", seq, switch, p, pick(switch.key, None)));
        v_flex()
            .id(("side-user-message", seq as u64))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.history.hovered_message = Some(seq);
                } else if this.history.hovered_message == Some(seq) {
                    this.history.hovered_message = None;
                }
                cx.notify();
            }))
            .w_full()
            .items_end()
            .gap(px(4.))
            .pt(px(10.))
            .when(linked, |column| {
                column.child(
                    div()
                        .text_color(p.faint)
                        .text_size(px(12.))
                        .child("From another session"),
                )
            })
            .child(
                div()
                    .w_full()
                    .flex()
                    .justify_end()
                    // A rewound message stays, dimmed; an earlier version being read shows as it was sent.
                    .when(rewound && !version.earlier, |row| row.opacity(0.5))
                    .child(match editing {
                        Some(editing) => self.render_editor(editing, p, cx),
                        None => {
                            user_message::user_prompt(text.to_string(), vec![], None, p, None, None).into_any_element()
                        }
                    }),
            )
            // While the message is edited, its time and actions step aside: the editor's own row is the only one.
            .when(editing.is_none(), |column| {
                column.child(
                    h_flex()
                        .h(px(24.))
                        .items_center()
                        .children(switcher)
                        .children(time)
                        .child(message_actions::render(seq, actions, count, at > 0, frame)),
                )
            })
            .when_some(asking, |column, rewinding| {
                column.child(self.render_rewind_confirm(rewinding, p, cx))
            })
            .children(earlier_note.map(|note| div().w_full().pt(px(6.)).child(note)))
            .into_any_element()
    }

    /// Show version `seq` of the message whose first version is `key`, or its latest (None), and scroll to it. The
    /// next draw lays the rows out again (`sync_history`).
    fn show_version(&mut self, key: i64, seq: Option<i64>, cx: &mut Context<Self>) {
        match seq {
            Some(seq) => self.history.versions.show(key, seq),
            None => self.history.versions.back(key),
        }
        self.history.versions.relayout(&self.blocks);
        if let Some(row) = self.history.versions.shown_row(key) {
            self.scroll.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            });
        }
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn history_failed_tool(
        &self,
        ix: usize,
        name: &str,
        summary: &str,
        id: &str,
        error: &str,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.history.open.contains(id);
        let row = nexus_desktop_composer::tool_rows::tool_row(
            ("side-tool", ix),
            glyph(Lucide::CircleX, p.destructive),
            name,
            summary,
            false,
            p,
        )
        .debug_selector(move || format!("side-tool-{ix}"))
        .child(
            div()
                .flex_none()
                .text_size(px(13.))
                .text_color(p.destructive)
                .child("Failed"),
        );
        let id = id.to_string();
        let row = if error.is_empty() {
            row
        } else {
            row.cursor_pointer()
                .child(crate::ui::buttons::disclosure("disclosure", open, p.faint))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.history.open.remove(&id) {
                        this.history.open.insert(id.clone());
                    }
                    cx.notify();
                }))
        };
        v_flex()
            .w_full()
            .gap(px(4.))
            .child(row)
            .when(open && !error.is_empty(), |column| {
                column.child(
                    div()
                        .w_full()
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .bg(p.raised)
                        .font_family("Geist Mono")
                        .text_size(px(11.5))
                        .line_height(px(18.))
                        .text_color(p.muted)
                        .child(error.to_string()),
                )
            })
            .into_any_element()
    }

    fn history_tool(
        &self,
        ix: usize,
        name: &str,
        summary: &str,
        call: &crate::code::ToolCall,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = call.id.clone();
        let open = self.history.open.contains(&id);
        let running = call.output.is_none() && self.summary.status.busy();
        let group: SharedString = format!("side-tool-row-{ix}").into();
        let row = nexus_desktop_composer::tool_rows::tool_row(
            ("side-tool", ix),
            nexus_desktop_composer::tool_rows::tool_mark(name, p),
            name,
            summary,
            running,
            p,
        )
        .debug_selector(move || format!("side-tool-{ix}"))
        .group(group.clone())
        .cursor_pointer()
        .child(
            div()
                .flex_none()
                .when(!open, |slot| {
                    slot.opacity(0.).group_hover(group.clone(), |style| style.opacity(1.))
                })
                .child(crate::ui::buttons::disclosure("disclosure", open, p.faint)),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            if !this.history.open.remove(&id) {
                this.history.open.insert(id.clone());
            }
            cx.notify();
        }));
        v_flex()
            .w_full()
            .gap(px(4.))
            .child(row)
            .when(open, |row| row.child(self.history_tool_output(ix, name, call, p, cx)))
            .into_any_element()
    }

    /// A turn's end, as the session's: the agent's mark and how it ended, then Copy on hover.
    #[allow(clippy::too_many_arguments)]
    fn history_turn(
        &self,
        ix: usize,
        seq: i64,
        status: nexus_workbench::event::TurnStatus,
        duration_ms: u64,
        cost_usd: Option<f64>,
        tokens: u64,
        model: Option<&str>,
        agent: nexus_workbench::event::SessionAgent,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use nexus_workbench::event::TurnStatus;
        let copy_key = -seq - 1;
        let copied = self.history.copied == Some(copy_key);
        // The latest answer's actions stay, as the session's do; they carry Bring back.
        let bring_back = (self.bring_back_turn() == Some(ix)).then(|| self.bring_back_action(p, cx));
        let shown = copied || bring_back.is_some() || self.history.hovered_turn.is_some_and(|(_, turn)| turn == seq);
        let frame = self.footer_frame(copy_key, shown, cx);
        let copy = crate::models::code_turns::turn_answer(&self.blocks, ix)
            .filter(|text| !text.trim().is_empty())
            .map(|text| {
                answer_footer::hover_button(
                    ("side-turn-copy", seq as u64),
                    if copied { Lucide::Check } else { Lucide::Copy },
                    if copied { "Copied" } else { "Copy" },
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.copy(copy_key, text.clone(), cx)))
            });
        let ended = match status {
            TurnStatus::Interrupted => Some("Stopped"),
            TurnStatus::Error => Some("Failed"),
            TurnStatus::Completed => None,
        };
        let name = model.map(code::model_label);
        let about = [
            Some(answer_footer::words(name.as_deref(), cost_usd, None)).filter(|words| !words.is_empty()),
            (duration_ms > 0).then(|| format!("Worked for {}", format::duration_precise(duration_ms))),
            (tokens > 0).then(|| format!("{} tokens", format::compact(tokens))),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        h_flex()
            .id(("side-turn-row", ix))
            .debug_selector(move || format!("side-turn-{ix}"))
            .w_full()
            .h(px(28.))
            .gap(px(8.))
            .child(answer_footer::line(
                ("side-turn", ix),
                ended.map(str::to_string).unwrap_or_default(),
                (!about.is_empty()).then(|| about.into()),
                Some(agent),
                status == TurnStatus::Error,
                frame,
                p,
            ))
            .child(div().flex_1())
            .child(message_actions::fade(
                "side-turn-actions-fade",
                h_flex().flex_none().gap(px(2.)).children(copy).children(bring_back),
                frame,
            ))
            .into_any_element()
    }

    /// The fade of the hover footer `key` names (a message's seq, a turn's `-seq - 1`): the session's footer motion.
    fn footer_frame(&self, key: i64, shown: bool, cx: &Context<Self>) -> Option<message_actions::Frame> {
        self.history.footers.borrow_mut().entry(key).or_default().update(
            shown,
            std::time::Instant::now(),
            cx.reduce_motion(),
        )
    }

    fn history_tool_output(
        &self,
        ix: usize,
        name: &str,
        call: &crate::code::ToolCall,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let all = self.history.all_output.contains(&call.id);
        let mut body = v_flex()
            .w_full()
            .pl(px(22.))
            .gap(px(6.))
            .child(tool_input::tool_input(name, call, p));
        if let Some(output) = &call.output {
            let preview = tool_rows::preview_output(&output.text);
            let shown = if all || preview.more == 0 {
                output.text.clone()
            } else {
                format!(
                    "{}\n{}\n{}",
                    preview.head,
                    tool_rows::more_lines_label(preview.more),
                    preview.tail
                )
            };
            body = body.child(tool_input::pre(shown, p));
            if !all && preview.more > 0 {
                let id = call.id.clone();
                body = body.child(
                    div()
                        .id(("side-output-all", ix))
                        .debug_selector(move || format!("side-output-all-{ix}"))
                        .text_size(px(12.5))
                        .text_color(p.muted)
                        .cursor_pointer()
                        .child(tool_rows::show_all_label(preview.total))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.history.all_output.insert(id.clone());
                            cx.notify();
                        })),
                );
            }
            if output.truncated {
                body = body.child(div().text_size(px(12.)).text_color(p.faint).child("Cut at 64 KiB."));
            }
        } else {
            body = body.child(div().text_size(px(12.)).text_color(p.faint).child("No result yet."));
        }
        body.into_any_element()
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
