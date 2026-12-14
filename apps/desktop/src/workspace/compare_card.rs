//! The compare card (board P4): when one parent turn started two subsessions or more on one task (one `group_id` and
//! the same prompt: one task sent to several agents or models), the parent's transcript shows one card in place of
//! their `start_session` rows, where each would show its own subsession card (`subsession_card.rs`). Subsessions one
//! turn started on different tasks keep their own cards (board P2). Its header says what the attempts were for, how
//! many there are and how many are done, with Stop all while any still works; a row per attempt gives its mark, agent,
//! model and state, its summary, "+14 −3 · 1 file · Tests: …", and Keep this one and Diff once done, or Open ↗ while it
//! works. Keep this one merges that attempt into the parent and discards the others (`subsession_merge.rs`).
//!
//! PRODUCT DECISION, not canon: the canon has no compare card in the transcript (the lead flagged it as a decision).
//! It is built only from canon parts: the frame, header line, Stop all and marks of the transcript's group card over
//! sub-agents (`crew_line/group.rs`; canon_transcript.py `agents`), and the per-attempt content and actions of the
//! Workbench's comparison group (canon_workbench_more.py `compare_group`: mark, agent, model, diff line, Open session,
//! Pick this one), worded as the spec's P4 board says. Its rules are `compare_card/rules.rs`.

mod rules;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::event::ThreadSummary;

use super::{View, Workspace};
use crate::code::{Block, Mark, ToolCall};
use crate::pages::ui;
use crate::palette::Palette;
pub(super) use rules::CompareSlot;
use rules::{Attempt, AttemptAction, AttemptState, FanOut, fan_out_of, prompt_of, slot};

/// The canon mark for an attempt's state. A discarded attempt reads as stopped; its word says which.
fn mark_of(state: AttemptState) -> Mark {
    match state {
        AttemptState::Running => Mark::Running,
        AttemptState::NeedsYou => Mark::Needs,
        AttemptState::Done => Mark::Done,
        AttemptState::Failed => Mark::Failed,
        AttemptState::Stopped | AttemptState::Discarded => Mark::Stopped,
    }
}

/// The subsessions session `parent` started, as the app last read them.
fn own_subsessions<'a>(workspace: &'a Workspace, parent: &str) -> Vec<&'a ThreadSummary> {
    workspace
        .projects
        .iter()
        .flat_map(|project| &project.sessions)
        .chain(&workspace.code_list.archived)
        .filter_map(|session| session.linked.as_deref())
        .filter(|session| session.parent_thread_id.as_deref() == Some(parent))
        .collect()
}

/// Where the transcript row of tool call `call` sits among a fan-out: the compare card, folded into it, or None (its
/// own subsession card, `subsession_card.rs`). Only a `start_session` row that started a session of a fan-out is
/// either, so a fan-out shows one compare card in place of its attempts' cards.
pub(super) fn compare_slot(workspace: &Workspace, call: &ToolCall) -> Option<CompareSlot> {
    let View::Code(view) = &workspace.view else {
        return None;
    };
    let child = call.output.as_ref()?.subsession.as_deref()?;
    let sessions = own_subsessions(workspace, &view.id);
    // The attempts' results, as the subsession cards read them when the blocks came in; their prompts, from the
    // `start_session` rows that started them.
    let prompt = |id: &str| start_prompt(&view.blocks, id);
    slot(
        fan_out_of(&view.id, child, &sessions, view.subsessions.results(), prompt),
        child,
    )
}

/// What the `start_session` call that started subsession `id` asked, among the transcript's `blocks`.
fn start_prompt(blocks: &[Block], id: &str) -> Option<String> {
    blocks.iter().find_map(|block| match block.inner() {
        Block::Tool { call, .. } if call.output.as_ref()?.subsession.as_deref() == Some(id) => {
            prompt_of(&call.input).map(str::to_string)
        }
        _ => None,
    })
}

/// The compare card for `fan_out`. Its actions go to the window (`subsession_merge.rs`).
pub(super) fn render_compare_card(fan_out: &FanOut, palette: Palette, cx: &mut Context<Workspace>) -> AnyElement {
    let stoppable = fan_out.stoppable();
    let now = crate::code::now_ms();
    let header = h_flex()
        .w_full()
        .gap(px(8.))
        .pb(px(4.))
        .px(px(8.))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(13.))
                .text_color(palette.foreground)
                .child(fan_out.header()),
        )
        .when(!stoppable.is_empty(), |line| {
            line.child(
                ui::ghost_button(("compare-stop-all", fan_out.group_key()), "Stop all", palette).on_click(cx.listener(
                    move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.stop_subsessions(stoppable.clone(), cx);
                    },
                )),
            )
        });
    let rows = fan_out
        .attempts
        .iter()
        .enumerate()
        .map(|(ix, attempt)| attempt_row(fan_out.group_key(), ix, attempt, now, palette, cx));
    v_flex()
        .id(("compare-card", fan_out.group_key()))
        .w_full()
        .gap(px(2.))
        .p(px(8.))
        .rounded(px(10.))
        .border_1()
        .border_color(palette.border)
        .bg(palette.raised)
        .child(header)
        .children(rows)
        .into_any_element()
}

/// One attempt: mark, agent, model and state; its summary; its numbers; its actions.
fn attempt_row(
    group: u64,
    ix: usize,
    attempt: &Attempt,
    now: i64,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let key = group.wrapping_mul(31).wrapping_add(ix as u64);
    let head = h_flex()
        .w_full()
        .gap(px(8.))
        .text_size(px(12.5))
        .child(super::crew_line::mark_view(mark_of(attempt.state), palette))
        .child(
            div()
                .flex_none()
                .text_color(palette.foreground)
                .child(super::code_dock::agent_name(attempt.agent)),
        )
        .children(attempt.model.as_deref().map(|model| {
            div()
                .flex_none()
                .truncate()
                .text_color(palette.text_2())
                .child(crate::code::model_label(model))
        }))
        .child(div().flex_1())
        .child(
            div()
                .flex_none()
                .text_color(palette.text_3())
                .child(attempt.state_word(now)),
        );
    let line = |text: String, mono: bool| {
        div()
            .w_full()
            .pl(px(24.))
            .truncate()
            .text_size(px(if mono { 11.5 } else { 12.5 }))
            .text_color(if mono { palette.text_3() } else { palette.text_2() })
            .when(mono, |line| line.font_family("monospace"))
            .child(text)
    };
    let actions: Vec<_> = attempt
        .actions()
        .into_iter()
        .map(|action| {
            let id = attempt.id.clone();
            let element_id = |name: &'static str| ElementId::NamedInteger(name.into(), key);
            match action {
                AttemptAction::Keep => ui::button(element_id("compare-keep"), "Keep this one", palette).on_click(
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.keep_subsession(id.clone(), cx);
                    }),
                ),
                AttemptAction::Diff => ui::ghost_button(element_id("compare-diff"), "Diff", palette).on_click(
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.review_subsession_diff(id.clone(), window, cx);
                    }),
                ),
                // #778: switch to open_subsession_beside
                AttemptAction::Open => ui::ghost_button(element_id("compare-open"), "Open \u{2197}", palette).on_click(
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.open_code(&id, window, cx);
                    }),
                ),
            }
        })
        .collect();
    v_flex()
        .id(ElementId::NamedInteger("compare-attempt".into(), key))
        .w_full()
        .gap(px(2.))
        .px(px(8.))
        .py(px(6.))
        .rounded(px(8.))
        .hover(|style| style.bg(palette.hover))
        .child(head)
        .children(attempt.summary.clone().map(|summary| line(summary, false)))
        .children(attempt.stat_line().map(|stat| line(stat, true)))
        .when(!actions.is_empty(), |row| {
            row.child(h_flex().pl(px(24.)).pt(px(2.)).gap(px(6.)).children(actions))
        })
        .into_any_element()
}

impl FanOut {
    /// A number for its elements' ids, from its group.
    fn group_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.group.hash(&mut hasher);
        hasher.finish()
    }
}
