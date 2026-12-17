//! A message the person sent, as the session's: the bubble at the right, its time under it, and Copy on hover, with
//! what the host adds ([`MessageSlots`](super::MessageSlots)).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_sessions::code;
use nexus_desktop_ui::palette::Palette;

use super::{Message, TranscriptHost, copy};
use crate::{answer_footer, message_actions, message_versions, user_message};

pub(super) fn message<H: TranscriptHost>(
    host: &H,
    ix: usize,
    message: Message,
    at: i64,
    text: &str,
    palette: Palette,
    cx: &mut Context<H>,
) -> AnyElement {
    let ids = H::IDS;
    let Message { seq, linked, rewound } = message;
    let version = host.state().versions.row(ix);
    let slots = host.message_slots(message, palette, cx);
    let editing = slots.editor.is_some();
    let copied = host.state().copied == Some(seq);
    let shown = copied || slots.under.is_some() || host.state().hovered_message == Some(seq);
    let frame = host.state().footer_frame(seq, shown, cx);
    let copy = {
        let text = text.to_string();
        answer_footer::hover_button(
            (ids.message_copy, seq as u64),
            if copied { Lucide::Check } else { Lucide::Copy },
            if copied { "Copied" } else { "Copy your message" },
            palette,
        )
        .on_click(cx.listener(move |this, _, _, cx| copy(this, seq, text.clone(), cx)))
    };
    let time = (at > 0).then(|| {
        let exact: SharedString = code::message_time_exact(at).into();
        let time = div()
            .id((ids.message_time, seq as u64))
            .text_size(px(12.))
            .text_color(palette.faint)
            .whitespace_nowrap()
            .tooltip(move |window, cx| Tooltip::new(exact.clone()).build(window, cx))
            .child(code::message_time(at, code::now_ms()));
        message_actions::fade(ids.message_time_fade, time, frame)
    });
    let count = 1 + slots.actions.len();
    let actions = h_flex().gap(px(2.)).children(slots.actions).child(copy);
    // An edited message's ‹ 2 / 2 ›, always shown, at the footer's left; under an earlier version, its note.
    let pick = |key: i64, to: Option<i64>| -> message_versions::Pick {
        Box::new(cx.listener(move |this, _, _, cx| show_version(this, key, to, cx)))
    };
    let switcher = version
        .switch
        .filter(|_| !editing)
        .map(|switch| message_versions::switcher(ids.version, seq, switch, palette, |to| pick(switch.key, Some(to))));
    let earlier_note = version
        .switch
        .filter(|_| version.earlier)
        .map(|switch| message_versions::earlier_note(ids.version_back, seq, switch, palette, pick(switch.key, None)));
    v_flex()
        .id((ids.message, seq as u64))
        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
            let state = this.state_mut();
            if *hovered {
                state.hovered_message = Some(seq);
            } else if state.hovered_message == Some(seq) {
                state.hovered_message = None;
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
                    .text_color(palette.faint)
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
                .child(slots.editor.unwrap_or_else(|| {
                    user_message::user_prompt(text.to_string(), vec![], None, palette, None, None).into_any_element()
                })),
        )
        // While the message is edited, its time and actions step aside: the editor's own row is the only one.
        .when(!editing, |column| {
            column.child(
                h_flex()
                    .h(px(24.))
                    .items_center()
                    .children(switcher)
                    .children(time)
                    .child(message_actions::render(seq, actions, count, at > 0, frame))
                    .children(slots.receipt.map(|receipt| receipt(frame))),
            )
        })
        .children(slots.under)
        .children(earlier_note.map(|note| div().w_full().pt(px(6.)).child(note)))
        .into_any_element()
}

/// Show version `seq` of the message whose first version is `key`, or its latest (None), and scroll to it. The next
/// draw lays the rows out again ([`sync`](super::sync)).
fn show_version<H: TranscriptHost>(host: &mut H, key: i64, seq: Option<i64>, cx: &mut Context<H>) {
    let (blocks, state, list) = host.parts_mut();
    match seq {
        Some(seq) => state.versions.show(key, seq),
        None => state.versions.back(key),
    }
    state.versions.relayout(blocks);
    if let Some(row) = state.versions.shown_row(key) {
        list.list.scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: px(0.),
        });
    }
    cx.notify();
}
