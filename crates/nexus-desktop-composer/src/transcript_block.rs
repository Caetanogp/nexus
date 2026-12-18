//! One transcript entry drawn: an answer's prose, a tool call's row, an answered request, an error or a notice. The
//! session view and the side chat draw their entries with it. Entries with actions or state of their own (a person's
//! message, a turn's end, a sub-agent) are drawn by their view and take an empty box here.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::text::{MarkdownPlugin, TextViewState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_models::agent_questions::{PLAN_TOOL, QUESTION_TOOL, questions_of, receipt_rows};
use nexus_desktop_models::code_blocks::Block;
use nexus_desktop_sessions::machines::OMITTED;
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::code_block::RunCommand;
use nexus_desktop_ui::external_link::{self, LinkHandler};
use nexus_desktop_ui::find_bar::reveal_bounds;
use nexus_desktop_ui::palette::Palette;
use nexus_desktop_ui::prose::prose_running;
use nexus_desktop_ui::receipt_row::receipt_row;
use nexus_workbench::event::Decision;

use crate::tool_rows::{answered_label, ask_line, tool_mark, tool_row};
use crate::transcript_lines::{error_row, notice_row, now_on};
use crate::user_message::user_bubble;

/// `run`: what Run on a shell block does; None while the answer streams, as the Nexus app offers it on a finished one.
/// `list`: the transcript's list, which Find's step scrolls; None outside a list (a side chat).
/// `files`: the session's file chips (`file_chips.rs`); None where a file has nowhere to open.
#[allow(clippy::too_many_arguments)]
pub fn render_block<P: MarkdownPlugin>(
    ix: usize,
    block: &Block,
    text: Option<Entity<TextViewState>>,
    run: Option<RunCommand>,
    list: Option<ListState>,
    palette: Palette,
    link: LinkHandler,
    files: Option<P>,
) -> AnyElement {
    match block {
        // A person's message has its actions; `Workspace::render_user` draws it.
        Block::User { text, .. } => user_bubble(text.clone(), Vec::new(), palette).into_any_element(),
        Block::Text(_) => match text {
            Some(view) => {
                let view = external_link::text_view(&view)
                    .on_link_click(move |href, event, window, cx| link(href, event, window, cx))
                    .selectable(true)
                    .selection_format(gpui_kit::component::text::SelectionFormat::Plain);
                let view = match files {
                    Some(files) => view.plugin(files),
                    None => view,
                };
                // Find's step scrolls the list to the match's line (`code_find.rs`).
                let view = match list {
                    Some(list) => view.on_reveal(move |bounds, _, _| reveal_bounds(&list, bounds)),
                    None => view,
                };
                div()
                    .w_full()
                    .text_size(px(14.))
                    .line_height(px(22.))
                    .child(prose_running(view, palette, run))
                    .into_any_element()
            }
            None => div().into_any_element(),
        },
        // A thought draws as `code_folds::thought_row`, which opens to its text.
        Block::Thinking(..) => div().into_any_element(),
        Block::Tool { name, summary, .. } => {
            tool_row(("tool", ix), tool_mark(name, palette), name, summary, false, palette).into_any_element()
        }
        Block::Approval {
            tool,
            answer: Some(Decision::Allow),
            input,
            message: Some(message),
            ..
        } if tool == QUESTION_TOOL
            && let Some(rows) = receipt_rows(&questions_of(input), message) =>
        {
            // An answered question reads back as "✓ 3 of 3 answered", then "1. Question → answer" (`question.tsx`).
            let numbered = rows.len() > 1;
            let head = if numbered {
                format!("{} of {} answered", rows.len(), rows.len())
            } else {
                "Answered".to_string()
            };
            v_flex()
                .id(("approval", ix))
                .w_full()
                .gap(px(2.))
                .child(
                    h_flex()
                        .min_h(px(28.))
                        .gap(px(8.))
                        .text_size(px(13.))
                        .child(glyph(Lucide::Check, palette.muted))
                        .child(div().text_color(palette.muted).child(head)),
                )
                .children(rows.into_iter().enumerate().map(|(ix, (question, answer))| {
                    receipt_row(ix, &question, Some(answer), numbered, palette).py(px(2.))
                }))
                .into_any_element()
        }
        // An answered tool request folds to the canon's one line: a mark, what was said, the command (TR-W1). Only a
        // denial's ✕ is red; its words keep the row's tone (TR-W8).
        Block::Approval {
            tool,
            answer: Some(answer @ (Decision::Allow | Decision::AllowSession | Decision::Deny)),
            summary,
            ..
        } if tool != QUESTION_TOOL && tool != PLAN_TOOL => {
            let mark = match answer {
                Decision::Deny => glyph(Lucide::CircleX, palette.status_failed),
                _ => glyph(Lucide::Check, palette.muted),
            };
            h_flex()
                .id(("approval", ix))
                .w_full()
                .min_h(px(28.))
                .gap(px(8.))
                .text_size(px(13.))
                .child(mark)
                .child(
                    div()
                        .flex_none()
                        .text_color(palette.muted)
                        .child(answered_label(tool, Some(*answer), false)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .font_family("Geist Mono")
                        .text_color(palette.faint)
                        .child(if summary.is_empty() {
                            tool.clone()
                        } else {
                            summary.clone()
                        }),
                )
                .into_any_element()
        }
        Block::Approval {
            tool, answer, moved, ..
        } => {
            let said = answered_label(tool, *answer, *moved);
            let color = if answer.is_none() {
                palette.foreground
            } else {
                palette.faint
            };
            h_flex()
                .id(("approval", ix))
                .w_full()
                .min_h(px(28.))
                .gap(px(8.))
                .text_size(px(13.))
                .child(tool_mark(tool, palette))
                .child(div().text_color(palette.muted).child(ask_line(tool)))
                .child(div().text_color(color).child(said))
                .into_any_element()
        }
        // Waiting behind the turn, a message shows in the dock.
        // A turn's end has Restore to here; `Workspace::render_turn` draws it.
        Block::Setup(_) | Block::Queued { .. } | Block::Plan(_) | Block::Turn { .. } | Block::Page { .. } => {
            div().into_any_element()
        }
        // The window draws an inbox message with its group (`agent_messages.rs`).
        Block::Inbox(_) => div().into_any_element(),
        // A sub-agent's row and its end have their own drawing (`Workspace::render_agent`, `render_agent_end`).
        Block::Agent(_) | Block::AgentEnd(_) => div().into_any_element(),
        // A watched command's row has its own drawing (`Workspace::render_watched`).
        Block::Watched(_) => div().into_any_element(),
        Block::Inside { block, .. } => render_block(ix, block, text, run, list, palette, link, files),
        Block::Error(error, detail) => error_row(ix, error, detail.as_deref(), palette).into_any_element(),
        Block::Omitted => div()
            .text_sm()
            .text_color(palette.faint)
            .child(OMITTED)
            .into_any_element(),
        // A notice reads as a divider: a hairline on each side of its text.
        Block::Notice(notice) | Block::KindedNotice { text: notice, .. } => notice_row(ix, notice.clone(), palette),
        Block::AccountMove { name, .. } => notice_row(ix, now_on(name.as_deref()), palette),
        // The window draws a voice call's card (`Workspace::render_code_item`): it keeps its open transcript.
        Block::Voice(_) => div().into_any_element(),
    }
}
