//! Other sessions' messages in a Code session's transcript (`Block::Inbox`), drawn in the grammar of a linked
//! session's message (`session_message.rs`, whose row helpers this module shares). A message is one 28 px folded row:
//! "Message from", the sender's agent logo and title, how it relates to this session, its first line, its age and its
//! state. A run of consecutive messages is one group: a stack of the senders' logos, "{n} messages from sessions", the
//! most urgent state, and a list that stops at 320 px and scrolls. Everything starts folded. The rules (grouping,
//! summaries, widths, words, fold keys) are plain functions in `inbox_rows.rs`.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::event::{InboxStatus, Sender, SessionAgent};

use super::super::code_view::CodeView;
use super::super::disc_stack::{STACK_DISC, disc_stack};
use super::super::inbox_rows::{self, Group, Mark, RowParts, Wait};
use super::super::{View, Workspace, session_message_body};
use super::{arrived_now, facts, fold_head, label, rail, session_title, tag};
use crate::code::Block;
use crate::models::inbox_message::InboxMessage;
use crate::motion;
use crate::palette::Palette;

/// How soon after a state changed its words may still swap in: a frame that draws it late still plays the motion.
const SWAP_WINDOW_MS: i64 = 600;

/// The hover keys of inbox rows and groups in `CodeView::hovered_message`, apart from events' seqs and the lead's
/// words (`i64::MIN + ix`).
const ROW_HOVER: i64 = i64::MIN / 2;
const GROUP_HOVER: i64 = i64::MIN / 4;

/// What every row in one draw shares.
struct Shared {
    parts: RowParts,
    wait: Wait,
    /// This session's agent, for the state's tooltip.
    agent: &'static str,
    logos: bool,
    now: i64,
    /// The person's rows in the tray, which go first.
    queued: usize,
}

impl Workspace {
    /// List row `ix`, an inbox block: its group drawn at its first block, nothing at the others. A waiting group draws
    /// in the tail instead, under the running turn ([`Workspace::render_pinned_agent_messages`]).
    pub(in crate::workspace) fn render_agent_message_slot(
        &self,
        ix: usize,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let View::Code(view) = &self.view else { return None };
        let group = inbox_rows::group_at(&view.blocks, ix)?;
        if group.pinned || group.start != ix {
            return None;
        }
        Some(self.agent_message_group(view, group, ix, palette, cx))
    }

    /// The waiting messages, after every other block and the working line, in inbox id order.
    pub(in crate::workspace) fn render_pinned_agent_messages(
        &self,
        view: &CodeView,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let last = view
            .blocks
            .iter()
            .rposition(|block| inbox_rows::message(block).is_some_and(InboxMessage::pinned))?;
        let group = inbox_rows::group_at(&view.blocks, last)?;
        // The tail is the list's row after the last block.
        Some(self.agent_message_group(view, group, view.blocks.len(), palette, cx))
    }

    /// One group: a single message's row, or the head of several with their list. `row`: the list row it draws in,
    /// measured again when it folds.
    fn agent_message_group(
        &self,
        view: &CodeView,
        group: Group,
        row: usize,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let messages = group.messages(&view.blocks);
        let key = group.key(&view.blocks);
        // The composer's width steps: Minimal and Classic draw the transcript the same (`composer_strip.rs`).
        let layout = self.composer.state(cx).layout;
        let queued = view
            .blocks
            .iter()
            .filter(|block| matches!(block, Block::Queued { .. }))
            .count()
            + self.sent_on_queue().len();
        let shared = Shared {
            parts: RowParts::at_steps(layout.strip.where_icons, layout.control_icons, layout.strip.two_rows),
            wait: if queued > 0 { Wait::YourMessage } else { Wait::Turn },
            queued,
            agent: self
                .code_session()
                .map_or("the agent", |session| crate::agents::ui(session.agent).short_name()),
            logos: crate::paths::agent_logos(),
            now: crate::code::now_ms(),
        };
        if let [message] = messages.as_slice() {
            let element = self.agent_message_row(view, message, key, row, true, &shared, palette, cx);
            return session_message_body::with_entrance(
                element,
                ("inbox-pop", message.inbox_id as u64),
                arrived_now(message.at, shared.now),
                motion::pop,
            );
        }
        let open = inbox_rows::group_open(&view.messages_turned, key);
        let states: Vec<InboxStatus> = messages.iter().map(|message| message.state).collect();
        // Waiting, the group counts the person's rows that go first ("3 waiting, after your 2").
        let summary = inbox_rows::group_summary(&states)
            .map(|summary| match group.pinned {
                true => inbox_rows::pinned_summary(&summary, shared.queued, self.code_running()),
                false => summary.words,
            })
            .unwrap_or_default();
        let count = messages.len();
        let newest = messages.iter().map(|message| message.at).max().unwrap_or(0);
        let joined = arrived_now(newest, shared.now);
        let id = format!("inbox-group-{key}");
        let words = h_flex()
            .min_w_0()
            .gap(px(4.))
            .child(label(
                inbox_rows::group_label(count, shared.parts.short_head).into(),
                id.clone(),
                palette,
            ))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(palette.muted)
                    .child(format!("· {summary}")),
            );
        // A message joining a folded group: the count rises into place (no pop for a folded group).
        let words = if joined && !open {
            motion::arrive(words, ("inbox-count", (key as u64) ^ count as u64), 4.).into_any_element()
        } else {
            words.into_any_element()
        };
        let urgent = messages
            .iter()
            .max_by_key(|message| inbox_rows::urgency(message.state))
            .copied();
        let head = fold_head(id, Some(open), palette)
            .role(Role::Button)
            .aria_label(inbox_rows::group_aria(count, &summary, open))
            .children(
                shared
                    .logos
                    .then(|| self.agent_message_stack(view, &messages, key, joined, shared.parts.stack, palette, cx)),
            )
            .child(words)
            .child(div().flex_1())
            .children((newest > 0).then(|| facts(crate::code::age(newest, shared.now), palette)))
            .children(urgent.map(|message| state_marks(inbox_rows::state_mark(message), palette)))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_agent_message(row, key, None, cx)));
        let rows: Vec<AnyElement> = messages
            .iter()
            .map(|message| {
                let element = self.agent_message_row(view, message, key, row, false, &shared, palette, cx);
                // A new row in an open group pops in; one that loads with it sits still.
                session_message_body::with_entrance(
                    element,
                    ("inbox-pop", message.inbox_id as u64),
                    open && arrived_now(message.at, shared.now),
                    motion::pop,
                )
            })
            .collect();
        v_flex()
            .w_full()
            .child(head)
            .child(motion::reveal(
                ("inbox-group-list", key as u64),
                open,
                open.then(|| {
                    rail(palette)
                        .child(
                            v_flex()
                                .id(("inbox-group-scroll", key as u64))
                                .w_full()
                                .max_h(px(320.))
                                .overflow_y_scroll()
                                .children(rows),
                        )
                        .into_any_element()
                }),
            ))
            .into_any_element()
    }

    /// One message's row, folded to one line or open on the rail. `single`: it is a group of one, and says "Message
    /// from".
    #[allow(clippy::too_many_arguments)]
    fn agent_message_row(
        &self,
        view: &CodeView,
        message: &InboxMessage,
        key: i64,
        row: usize,
        single: bool,
        shared: &Shared,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = message.inbox_id;
        let open = inbox_rows::row_open(&view.messages_turned, key, id);
        let hover = ROW_HOVER + id;
        let hovered = view.hovered_message == Some(hover) || view.copied == Some(hover);
        let Sender::Session { thread_id, title } = &message.from;
        let agent = self.sender_agent(message);
        let state = inbox_rows::state_words(message, shared.wait, clock);
        let aria = inbox_rows::row_aria(
            title,
            agent.map(|agent| crate::agents::ui(agent).short_name()),
            message.relation,
            &state,
            open,
        );
        let group = format!("inbox-row-{id}");
        let actions = h_flex()
            .flex_none()
            .gap(px(2.))
            .child(self.open_button(("inbox-open", id as u64), thread_id, palette, cx))
            .when(!open, |actions| {
                actions.child(self.copy_button(hover, &message.text, view.copied == Some(hover), palette, cx))
            });
        let first = inbox_rows::first_line(&message.text).to_string();
        let head = fold_head(group.clone(), Some(open), palette)
            .role(Role::Button)
            .aria_label(aria)
            .when(single, |head| {
                head.child(label("Message from".into(), group.clone(), palette))
            })
            // A box under 600 px moves the relation tag into the logo's tooltip.
            .child(sender_mark(
                id,
                agent,
                (!shared.parts.relation).then(|| inbox_rows::relation_word(message.relation)),
                shared.logos,
                palette,
            ))
            .child(session_title(title, palette).max_w(px(220.)))
            .when(shared.parts.relation, |head| {
                head.child(tag(inbox_rows::relation_word(message.relation), palette))
            })
            .child(match (shared.parts.first_line && !open, first.is_empty()) {
                (true, false) => div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(palette.muted)
                    .child(first)
                    .into_any_element(),
                _ => div().flex_1().into_any_element(),
            })
            .child(motion::fade_to(
                actions,
                ("inbox-actions", id as u64),
                if hovered { 1. } else { 0. },
            ))
            .child(facts(crate::code::age(message.at, shared.now), palette))
            .child(inbox_state(message, &state, hovered, shared, palette))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_agent_message(row, key, Some(id), cx)));
        let selector = group.clone();
        let body = v_flex()
            .w_full()
            .debug_selector(move || selector)
            .child(head)
            .child(motion::reveal(
                ("inbox-row-body", id as u64),
                open,
                open.then(|| {
                    rail(palette)
                        .pt(px(4.))
                        .pb(px(4.))
                        .child(session_message_body::render(
                            format!("inbox-body-{id}"),
                            &message.text,
                            palette,
                        ))
                        .into_any_element()
                }),
            ));
        self.track_hover(body, hover, cx)
    }

    /// A group's senders as a stack of their logos (`stack` of them, then "+N"), spread under the pointer; the newest
    /// disc fades in as it joins.
    #[allow(clippy::too_many_arguments)]
    fn agent_message_stack(
        &self,
        view: &CodeView,
        messages: &[&InboxMessage],
        key: i64,
        joined: bool,
        stack: usize,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hover = GROUP_HOVER - key.rem_euclid(1 << 40);
        let spread = view.hovered_message == Some(hover);
        let senders: Vec<(String, Option<SessionAgent>)> = messages
            .iter()
            .map(|message| {
                let Sender::Session { title, .. } = &message.from;
                (title.clone(), self.sender_agent(message))
            })
            .collect();
        // One disc per distinct agent: three messages from one sender draw one logo.
        let (agents, more) = inbox_rows::stack_agents(senders.iter().map(|(_, agent)| *agent), stack);
        // The newest message fades its disc in only when its agent is new to the stack.
        let newest = senders.last().map(|(_, agent)| *agent);
        let newest_joins = joined
            && senders.len() > 1
            && !senders[..senders.len() - 1]
                .iter()
                .any(|(_, agent)| Some(*agent) == newest);
        let last = agents.len();
        let discs = agents
            .iter()
            .enumerate()
            .map(|(index, agent)| {
                let disc = div()
                    .id(SharedString::from(format!("inbox-disc-{key}-{index}")))
                    .flex_none()
                    .size(px(STACK_DISC))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    // The Claude mark reads too faint on `selected` in light: a ring on the page's ground instead.
                    .bg(if palette.dark {
                        palette.selected
                    } else {
                        palette.background
                    })
                    .when(!palette.dark, |disc| disc.border_1().border_color(palette.border))
                    .child(agent_logo(*agent, palette));
                if newest_joins && more == 0 && index + 1 == last && Some(*agent) == newest {
                    // `fade_in` gives an element that is no longer a `Stateful<Div>`: wrap it in one.
                    div()
                        .id(SharedString::from(format!("inbox-disc-in-{key}-{index}")))
                        .flex_none()
                        .child(motion::fade_in(disc, ("inbox-disc-fade", (key as u64) ^ index as u64)))
                } else {
                    disc
                }
            })
            .collect();
        // Each sender once, in first-seen order.
        let mut names: Vec<String> = Vec::new();
        for (title, agent) in &senders {
            let name = match agent {
                Some(agent) => format!("{title} ({})", crate::agents::ui(*agent).short_name()),
                None => title.clone(),
            };
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let tip = format!("From {}", names.join(", "));
        h_flex()
            .id(("inbox-stack", key as u64))
            .flex_none()
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if let View::Code(view) = &mut this.view {
                    if *hovered {
                        view.hovered_message = Some(hover);
                    } else if view.hovered_message == Some(hover) {
                        view.hovered_message = None;
                    }
                    cx.notify();
                }
            }))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child(disc_stack(&format!("inbox-stack-{key}"), discs, more, spread, palette))
            .into_any_element()
    }

    /// The agent that wrote `message`: the one it recorded, else the one its sender's session runs now. None for an
    /// older message whose sender is no longer listed.
    fn sender_agent(&self, message: &InboxMessage) -> Option<SessionAgent> {
        let Sender::Session { thread_id, .. } = &message.from;
        message
            .agent
            .or_else(|| self.session_by_id(thread_id).map(|session| session.agent))
    }

    /// Open or fold a group (`id` None) or one message in it, then measure its list row again.
    fn toggle_agent_message(&mut self, row: usize, key: i64, id: Option<i64>, cx: &mut Context<Self>) {
        if let View::Code(view) = &mut self.view {
            match id {
                Some(id) => inbox_rows::toggle_row(&mut view.messages_turned, key, id),
                None => inbox_rows::toggle_group(&mut view.messages_turned, key),
            }
            view.list.remeasure_items(row..row + 1);
            cx.notify();
        }
    }
}

/// An agent's 12 px logo, or a neutral agent glyph when nothing says which agent it was.
fn agent_logo(agent: Option<SessionAgent>, palette: Palette) -> AnyElement {
    match agent {
        Some(agent) => super::super::model_menu::maker_mark(super::super::new_code::agent_maker(agent), 12., palette),
        None => Icon::new(Lucide::Bot)
            .size(px(12.))
            .text_color(palette.muted)
            .into_any_element(),
    }
}

/// The sender's agent: its logo with its name as tooltip and label, or its name tag when Settings › Agent logos is
/// off. The logo never goes without a name: an unknown agent is "Agent". `relation`: the relation
/// word, when the row has no room for its tag.
fn sender_mark(
    id: i64,
    agent: Option<SessionAgent>,
    relation: Option<&'static str>,
    logos: bool,
    palette: Palette,
) -> AnyElement {
    let name = agent.map_or("Agent", |agent| crate::agents::ui(agent).short_name());
    let tip: SharedString = match relation {
        Some(relation) => format!("{name} · {relation}").into(),
        None => name.into(),
    };
    if !logos {
        return div()
            .id(("inbox-agent", id as u64))
            .flex_none()
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child(tag(name, palette))
            .into_any_element();
    }
    div()
        .id(("inbox-agent", id as u64))
        .flex_none()
        .role(Role::Image)
        .aria_label(name)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(agent_logo(agent, palette))
        .into_any_element()
}

/// A state's mark: a 12 px icon in `faint`, two overlapping checks once read (as a message's receipt).
fn state_marks(mark: Mark, palette: Palette) -> Div {
    let icon = |name: Lucide| Icon::new(name).size(px(12.)).text_color(palette.faint);
    let marks = h_flex().flex_none();
    match mark {
        Mark::Clock => marks.child(icon(Lucide::Clock)),
        Mark::Check => marks.child(icon(Lucide::Check)),
        Mark::DoubleCheck => marks
            .child(icon(Lucide::Check))
            .child(div().ml(px(-7.)).child(icon(Lucide::Check))),
        Mark::Ban => marks.child(icon(Lucide::Ban)),
        Mark::TimerOff => marks.child(icon(Lucide::TimerOff)),
        Mark::Archive => marks.child(icon(Lucide::Archive)),
    }
}

/// A row's state: its mark, then its words (delivered and read show theirs under the pointer, as the receipt does;
/// at a narrow width they move to the tooltip). A state that just changed swaps in.
fn inbox_state(message: &InboxMessage, words: &str, hovered: bool, shared: &Shared, palette: Palette) -> AnyElement {
    let id = message.inbox_id as u64;
    let tip = inbox_rows::state_tip(message, shared.wait, shared.agent, clock);
    let tip: SharedString = if shared.parts.state_words {
        tip.into()
    } else {
        format!("{words}. {tip}").into()
    };
    let shown = !inbox_rows::words_on_hover(message.state) || hovered;
    let state = h_flex()
        .id(("inbox-state", id))
        .flex_none()
        .gap(px(6.))
        .text_size(px(13.))
        .text_color(palette.faint)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(state_marks(inbox_rows::state_mark(message), palette))
        .when(shared.parts.state_words, |state| {
            state.child(motion::fade_to(
                div().whitespace_nowrap().child(words.to_string()),
                ("inbox-state-words", id),
                if shown { 1. } else { 0. },
            ))
        });
    let swapped =
        message.state != InboxStatus::Pending && (0..SWAP_WINDOW_MS).contains(&(shared.now - message.state_at));
    if swapped {
        motion::arrive(state, ("inbox-swap", id << 3 | message.state as u64), 4.).into_any_element()
    } else {
        state.into_any_element()
    }
}

/// A moment's local time, "14:06".
fn clock(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at)
        .map(|at| at.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_default()
}
