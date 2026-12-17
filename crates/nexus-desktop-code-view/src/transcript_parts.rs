//! Pieces of the Code transcript that hold no state: a sub-agent's end, a message's receipt, and the rewind and
//! restore confirmations, which take their clicks as closures. The app's `workspace/code_view.rs` draws them.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_sessions::code::AgentEnd;
use nexus_desktop_sessions::transcript_reading::{Receipt, restore_question};
use nexus_desktop_ui::card_buttons::answer_button;
use nexus_desktop_ui::glass::FloatingGround;
use nexus_desktop_ui::palette::Palette;

use crate::state::{RestoreStep, Rewinding};

/// The end of a sub-agent's open body (`AgentBody`): "Starting…" or "No steps recorded." when nothing went under it,
/// the text it is still writing, and its result once it stopped running.
pub fn render_agent_end(end: &AgentEnd, draft: Option<&str>, palette: Palette) -> AnyElement {
    let draft = draft.filter(|_| end.running);
    let quiet = (end.empty && draft.is_none()).then_some(if end.running {
        "Starting…"
    } else {
        "No steps recorded."
    });
    let outcome = end.outcome.as_deref().filter(|_| !end.running);
    v_flex()
        .w_full()
        .gap(px(6.))
        .text_size(px(13.))
        .line_height(px(20.))
        .when_some(quiet, |body, quiet| {
            body.child(div().text_color(palette.faint).child(quiet))
        })
        .when_some(draft, |body, draft| {
            body.child(div().text_color(palette.muted).child(draft.to_string()))
        })
        .when_some(outcome, |body, outcome| {
            body.child(
                v_flex()
                    .w_full()
                    .gap(px(4.))
                    .pt(px(4.))
                    .child(div().text_size(px(11.)).text_color(palette.faint).child("Result"))
                    .child(div().text_color(palette.muted).child(outcome.to_string())),
            )
        })
        .into_any_element()
}

/// The receipt under a message, at its right: one check once sent, two once read, quiet. While the message is
/// hovered the words fade in beside them ("Read 14:02", "Sent") with the rest of the footer (`frame`); hidden, they
/// keep their place, so nothing moves.
pub fn render_receipt(
    seq: i64,
    receipt: Receipt,
    agent: &'static str,
    frame: Option<nexus_desktop_composer::message_actions::Frame>,
    palette: Palette,
) -> AnyElement {
    let clock = |at: i64| {
        chrono::DateTime::from_timestamp_millis(at)
            .map(|at| at.with_timezone(&chrono::Local).format("%H:%M").to_string())
            .unwrap_or_default()
    };
    let (words, tip): (String, SharedString) = match receipt {
        Receipt::Sent => ("Sent".into(), format!("Sent, not read by {agent} yet").into()),
        Receipt::Read(Some(at)) => (
            format!("Read {}", clock(at)),
            format!("Read by {agent} at {}", clock(at)).into(),
        ),
        Receipt::Read(None) => ("Read".into(), format!("Read by {agent}").into()),
    };
    let check = || Icon::new(Lucide::Check).size(px(12.)).text_color(palette.faint);
    h_flex()
        .id(("user-read", seq as u64))
        .debug_selector(|| "user-read".into())
        .flex_none()
        .h(px(24.))
        .pl(px(4.))
        .gap(px(4.))
        .text_size(px(12.))
        .text_color(palette.faint)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(nexus_desktop_composer::message_actions::fade(
            "user-read-words",
            div().whitespace_nowrap().child(words),
            frame,
        ))
        .child(
            h_flex()
                .debug_selector(|| "user-read-checks".into())
                .child(check())
                .when(matches!(receipt, Receipt::Read(_)), |checks| {
                    checks.child(div().ml(px(-7.)).child(check()))
                }),
        )
        .into_any_element()
}

/// The receipt under a message Nexus holds that the agent does not have yet, such as one on its way to a cloud machine
/// that is starting: one check, as a sent message's, with what it waits for beside it. The words always show: the
/// message has no hover footer while it waits, and they say why it has not been read.
pub fn render_waiting_receipt(
    id: impl Into<ElementId>,
    words: SharedString,
    tip: SharedString,
    palette: Palette,
) -> AnyElement {
    h_flex()
        .id(id)
        .debug_selector(|| "waiting-receipt".into())
        .flex_none()
        .h(px(24.))
        .pl(px(4.))
        .gap(px(4.))
        .text_size(px(12.))
        .text_color(palette.faint)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(div().whitespace_nowrap().child(words))
        .child(Icon::new(Lucide::Check).size(px(12.)).text_color(palette.faint))
        .into_any_element()
}

/// Rewind's confirmation under a message (`user-message.tsx`'s popover): what it does and what it leaves, then
/// Cancel and Rewind.
pub fn render_rewind_confirm(
    rewinding: &Rewinding,
    palette: Palette,
    cancel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    confirm: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let busy = rewinding.busy;
    v_flex()
        .w(px(320.))
        .gap(px(8.))
        .p(px(12.))
        .rounded(px(12.))
        .floating_ground(12., palette.pop, false, &palette)
        .shadow_md()
        .child(
            div()
                .text_size(px(13.5))
                .font_weight(FontWeight::MEDIUM)
                .child("Rewind to before this message?"),
        )
        .child(div().text_size(px(12.5)).line_height(px(18.)).text_color(palette.muted).child(
            "The prompt returns to the composer. Later messages stay visible, dimmed. Files, past commands, connector \
             changes, and pushes stay unchanged.",
        ))
        .when_some(rewinding.error.clone(), |card, error| {
            card.child(div().text_size(px(12.5)).text_color(palette.destructive).child(error))
        })
        .child(
            h_flex()
                .justify_end()
                .gap(px(8.))
                .child(
                    answer_button("rewind-cancel", "Cancel", false, !busy, palette)
                        .on_click(cancel),
                )
                .child(
                    answer_button(
                        "rewind-confirm",
                        if busy { "Rewinding…" } else { "Rewind" },
                        true,
                        !busy,
                        palette,
                    )
                    .on_click(confirm),
                ),
        )
}

/// "Restore to here"'s confirmation (`revert-turn.tsx`'s popover): how many files would change, then Cancel and
/// Restore. A failure says why, with Close.
pub fn render_restore_confirm(
    step: &RestoreStep,
    palette: Palette,
    cancel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    confirm: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let (said, failed): (SharedString, bool) = match step {
        RestoreStep::Counting => ("Checking what would change…".into(), false),
        RestoreStep::Ready(files) | RestoreStep::Restoring(files) => (restore_question(*files).into(), false),
        RestoreStep::Failed(error) => (error.clone(), true),
    };
    let restoring = matches!(step, RestoreStep::Restoring(_));
    v_flex()
        .w(px(320.))
        .gap(px(8.))
        .p(px(12.))
        .rounded(px(12.))
        .floating_ground(12., palette.pop, false, &palette)
        .shadow_md()
        .child(
            div()
                .text_size(px(13.5))
                .font_weight(FontWeight::MEDIUM)
                .child("Restore to this turn?"),
        )
        .child(
            div()
                .text_size(px(12.5))
                .line_height(px(18.))
                .text_color(if failed { palette.destructive } else { palette.muted })
                .child(said),
        )
        .child(
            h_flex()
                .justify_end()
                .gap(px(8.))
                .child(
                    answer_button(
                        "restore-cancel",
                        if failed { "Close" } else { "Cancel" },
                        false,
                        !restoring,
                        palette,
                    )
                    .on_click(cancel),
                )
                .when(!failed, |row| {
                    row.child(
                        answer_button(
                            "restore-confirm",
                            if restoring { "Restoring…" } else { "Restore" },
                            true,
                            matches!(step, RestoreStep::Ready(_)),
                            palette,
                        )
                        .on_click(confirm),
                    )
                }),
        )
}
