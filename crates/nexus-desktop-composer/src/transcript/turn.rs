//! A turn's end, as the session's: the agent's mark and how it ended, then Copy and the host's action on hover.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_models::code_blocks::Block;
use nexus_desktop_models::code_turns::turn_answer;
use nexus_desktop_sessions::code;
use nexus_desktop_ui::format;
use nexus_desktop_ui::palette::Palette;
use nexus_workbench::event::TurnStatus;

use super::{TranscriptHost, copy};
use crate::{answer_footer, message_actions};

/// The turn `block` ends, at `ix`. Any other block draws nothing.
pub(super) fn turn<H: TranscriptHost>(
    host: &H,
    ix: usize,
    block: &Block,
    palette: Palette,
    cx: &mut Context<H>,
) -> AnyElement {
    let Block::Turn {
        seq,
        status,
        duration_ms,
        cost_usd,
        tokens,
        model,
        agent,
        ..
    } = block
    else {
        return div().into_any_element();
    };
    let (ids, seq) = (H::IDS, *seq);
    let copy_key = -seq - 1;
    let copied = host.state().copied == Some(copy_key);
    let action = host.turn_action(ix, palette, cx);
    let hovered = host.state().hovered_turn.is_some_and(|(_, turn)| turn == seq);
    let shown = copied || action.is_some() || hovered;
    let frame = host.state().footer_frame(copy_key, shown, cx);
    let copy = turn_answer(host.blocks(), ix)
        .filter(|text| !text.trim().is_empty())
        .map(|text| {
            answer_footer::hover_button(
                (ids.turn_copy, seq as u64),
                if copied { Lucide::Check } else { Lucide::Copy },
                if copied { "Copied" } else { "Copy" },
                palette,
            )
            .on_click(cx.listener(move |this, _, _, cx| copy(this, copy_key, text.clone(), cx)))
        });
    let ended = match status {
        TurnStatus::Interrupted => Some("Stopped"),
        TurnStatus::Error => Some("Failed"),
        TurnStatus::Completed => None,
    };
    let name = model.as_deref().map(code::model_label);
    let about = [
        Some(answer_footer::words(name.as_deref(), *cost_usd, None)).filter(|words| !words.is_empty()),
        (*duration_ms > 0).then(|| format!("Worked for {}", format::duration_precise(*duration_ms))),
        (*tokens > 0).then(|| format!("{} tokens", format::compact(*tokens))),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    h_flex()
        .id((ids.turn_row, ix))
        .debug_selector(move || format!("{}-{ix}", ids.turn))
        .w_full()
        .h(px(28.))
        .gap(px(8.))
        .child(answer_footer::line(
            (ids.turn, ix),
            ended.map(str::to_string).unwrap_or_default(),
            (!about.is_empty()).then(|| about.into()),
            Some(agent.unwrap_or_else(|| host.agent(ix))),
            *status == TurnStatus::Error,
            frame,
            palette,
        ))
        .child(div().flex_1())
        .child(message_actions::fade(
            ids.turn_fade,
            h_flex().flex_none().gap(px(2.)).children(copy).children(action),
            frame,
        ))
        .into_any_element()
}
