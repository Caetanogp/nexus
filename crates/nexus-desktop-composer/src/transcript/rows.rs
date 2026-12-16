//! One row of a transcript: its lead (a card's header, "Show N earlier steps", a fold's row), then its block.

use std::sync::Arc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_models::code_blocks::Block;
use nexus_desktop_models::code_turns::turn_of;
use nexus_desktop_sessions::code::TodoStatus;
use nexus_desktop_sessions::code_folds::{self, Head, Place, hidden_tool};
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::external_link::{self, LinkHandler};
use nexus_desktop_ui::fold_rows::{self, INDENT};
use nexus_desktop_ui::motion;
use nexus_desktop_ui::palette::Palette;

use super::{TranscriptHost, message, tools, turn};
use crate::status_marks::agent_mark;
use crate::transcript_block::render_block;

/// One block's row, in the session's column: its lead, then the block unless its fold is closed. The host puts it in
/// its own column and pads it.
pub fn item<H: TranscriptHost>(
    host: &H,
    ix: usize,
    place: &Place,
    palette: Palette,
    cx: &mut Context<H>,
) -> AnyElement {
    let block = &host.blocks()[ix];
    if let Block::Tool { name, .. } = block.inner()
        && hidden_tool(name)
    {
        return div().into_any_element();
    }
    if matches!(block.inner(), Block::Queued { .. }) {
        return div().into_any_element();
    }
    let ids = H::IDS;
    let lead = lead::<H>(place, palette, cx);
    let lead = (!lead.is_empty()).then(|| v_flex().w_full().pt(px(if ix == 0 { 0. } else { 14. })).children(lead));
    // A row in a card or fold eases open and closed, as the session's do (`code_view.rs`).
    let moving = host.list().moving(ix);
    let in_fold = place.hidden || place.depth > 0 || moving.is_some();
    let fold_id = (ids.fold_row, ix);
    // Every row of a turn, a closed fold's header row among them, shows the turn's hover footer, as the session's
    // rows do (`code_view.rs`).
    let turn = turn_of(host.blocks(), ix);
    let track_turn = |row: Stateful<Div>, cx: &mut Context<H>| {
        row.when_some(turn, |row, seq| {
            row.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let state = this.state_mut();
                if *hovered {
                    state.hovered_turn = Some((ix, seq));
                } else if state.hovered_turn.is_some_and(|(row, _)| row == ix) {
                    state.hovered_turn = None;
                }
                cx.notify();
            }))
        })
    };
    if place.hidden && moving.is_none() {
        return track_turn(div().id((ids.row, ix)).w_full(), cx)
            .children(lead)
            .child(motion::reveal(fold_id, false, None))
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
            .border_color(palette.border)
    } else {
        v_flex().w_full().pl(px(INDENT * agent_depth as f32))
    };
    let top = match block.inner() {
        Block::Turn { .. } if !first => px(4.),
        Block::User { .. } if !first => px(14.),
        _ => top,
    };
    let body = column.pt(top).child(draw(host, ix, block.inner(), palette, cx));
    let body = if in_fold {
        motion::reveal(fold_id, !place.hidden, Some(body.into_any_element())).into_any_element()
    } else {
        body.into_any_element()
    };
    track_turn(div().id((ids.row, ix)).w_full(), cx)
        .children(lead)
        .child(body)
        .into_any_element()
}

/// What a block draws above its own row: its card's header, "Show N earlier steps", its fold's row.
fn lead<H: TranscriptHost>(place: &Place, palette: Palette, cx: &mut Context<H>) -> Vec<AnyElement> {
    let ids = H::IDS;
    let mut lead = Vec::new();
    if let Some(head) = &place.header {
        lead.push(fold_head::<H>(ids.work, head, 0, palette, cx));
    }
    if let Some((key, steps)) = place.earlier {
        lead.push(
            fold_rows::earlier_row(ids.earlier, key, steps, palette)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.state_mut().all_folds.insert(key);
                    cx.notify();
                }))
                .into_any_element(),
        );
    }
    if let Some(head) = &place.fold {
        lead.push(fold_head::<H>(ids.fold, head, 1, palette, cx));
    }
    lead
}

fn fold_head<H: TranscriptHost>(
    kind: &'static str,
    head: &Head,
    depth: u8,
    palette: Palette,
    cx: &mut Context<H>,
) -> AnyElement {
    let (key, open) = (head.key, head.open);
    let anchor = key.anchor();
    code_folds::head_row(kind, head, depth, palette)
        .debug_selector(move || format!("{kind}-{anchor}"))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.state_mut().folds.insert(key, !open);
            cx.notify();
        }))
        .into_any_element()
}

fn open_link() -> LinkHandler {
    Arc::new(|href, _, _, cx| external_link::open(href, cx))
}

fn draw<H: TranscriptHost>(host: &H, ix: usize, block: &Block, palette: Palette, cx: &mut Context<H>) -> AnyElement {
    match block {
        Block::Text(_) => render_block(
            ix,
            block,
            host.text(ix),
            None,
            None,
            palette,
            open_link(),
            host.files(palette),
        ),
        Block::User {
            seq,
            at,
            text,
            from,
            rewound,
            ..
        } => {
            let sent = super::Message {
                seq: *seq,
                linked: from.is_some(),
                rewound: *rewound,
            };
            message::message(host, ix, sent, *at, text, palette, cx)
        }
        Block::Thinking(text, ms) => thought::<H>(host, ix, text, *ms, palette, cx),
        Block::Tool {
            name,
            summary,
            call,
            error: Some(error),
            ..
        } => tools::failed(host, ix, name, summary, &call.id, error, palette, cx),
        Block::Tool {
            name, summary, call, ..
        } => tools::tool(host, ix, name, summary, call, palette, cx),
        Block::Turn { .. } => turn::turn(host, ix, block, palette, cx),
        Block::Agent(agent) => h_flex()
            .w_full()
            .min_h(px(28.))
            .gap(px(8.))
            .text_size(px(13.))
            .child(agent_mark(ix, agent.status, palette))
            .child(
                div()
                    .flex_none()
                    .text_color(palette.foreground)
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
                    .text_color(palette.faint)
                    .child(agent.aside().unwrap_or_default().to_string()),
            )
            .into_any_element(),
        Block::AgentEnd(end) => div()
            .text_size(px(13.))
            .text_color(palette.muted)
            .children(end.outcome.clone())
            .into_any_element(),
        Block::Plan(todos) => v_flex()
            .gap(px(4.))
            .text_size(px(13.))
            .children(todos.iter().map(|todo| {
                h_flex()
                    .gap(px(8.))
                    .child(glyph(
                        if todo.status == TodoStatus::Completed {
                            Lucide::SquareCheck
                        } else {
                            Lucide::Square
                        },
                        palette.faint,
                    ))
                    .child(todo.content.clone())
            }))
            .into_any_element(),
        Block::Page { title, page_id, .. } => div()
            .p(px(12.))
            .rounded(px(12.))
            .bg(palette.raised)
            .child(title.clone().unwrap_or_else(|| page_id.clone()))
            .into_any_element(),
        block => render_block(ix, block, None, None, None, palette, open_link(), None::<H::Files>),
    }
}

fn thought<H: TranscriptHost>(
    host: &H,
    ix: usize,
    text: &str,
    ms: Option<u64>,
    palette: Palette,
    cx: &mut Context<H>,
) -> AnyElement {
    let ids = H::IDS;
    let key = format!("thought-{ix}");
    let open = host.state().open.contains(&key);
    v_flex()
        .w_full()
        .child(
            fold_rows::thought_head(ids.thought, ix as u64, ms, open, palette)
                .on_click(cx.listener(move |this, _, _, cx| toggle(this, &key, cx))),
        )
        .child(motion::reveal(
            (ids.thought_body, ix),
            open,
            Some(fold_rows::thought_body(text, palette).into_any_element()),
        ))
        .into_any_element()
}

/// Open the row `key` names, or close it.
pub(super) fn toggle<H: TranscriptHost>(host: &mut H, key: &str, cx: &mut Context<H>) {
    let open = &mut host.state_mut().open;
    if !open.remove(key) {
        open.insert(key.to_string());
    }
    cx.notify();
}
