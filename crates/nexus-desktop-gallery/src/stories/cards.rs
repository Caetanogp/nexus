//! Cards and rows: a permission request, a dock card, fold rows and settings fields (`permission_cards.rs`,
//! `card_buttons.rs`, `fold_rows.rs`, `receipt_row.rs`, `settings_fields.rs`).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::InputState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::buttons::{glyph, permission_button};
use nexus_desktop_ui::card_buttons::{answer_button, card, card_head, reason_field};
use nexus_desktop_ui::fold_rows::{earlier_row, head_row, thought_body, thought_box, thought_head};
use nexus_desktop_ui::permission_cards as permission;
use nexus_desktop_ui::receipt_row::receipt_row;
use nexus_desktop_ui::settings_fields::SettingsFields;

use crate::sheet::{Sheet, cell};
use crate::stage::Stage;

const WIDTH: f32 = 560.;

pub fn permission_card(s: &mut Sheet, _: &mut Window, _: &mut Context<Stage>) {
    let p = s.palette();
    let request = |id: &str, busy: bool, enabled: bool, error: Option<&str>| {
        let actions = permission::request_actions()
            .gap(px(8.))
            .child(permission_button(
                SharedString::from(format!("{id}-deny")),
                "Deny",
                false,
                enabled,
                p,
            ))
            .child(permission::allow_button(format!("{id}-allow").into(), enabled, p));
        card(p)
            .w(px(WIDTH))
            .child(permission::request_head(
                id,
                "Bash",
                "cargo test -p nexus-desktop-ui",
                None,
                true,
                busy,
                p,
            ))
            .child(permission::request_folder(id, "~/code/nexus".into(), p))
            .child(permission::request_reason(
                id,
                "Run the UI crate's tests after the change.".into(),
                p,
            ))
            .child(permission::exact_request(
                id,
                "cargo test -p nexus-desktop-ui --lib -- --test-threads 4 tooltip::".into(),
                p,
            ))
            .children(error.map(|error| permission::request_error(id, error.to_string(), p)))
            .child(permission::request_footer(
                "Runs once, in this folder".into(),
                actions,
                p,
            ))
    };
    s.block("waiting for an answer", request("open", false, true, None));
    s.block("sending the answer", request("busy", true, false, None));
    s.block(
        "an error",
        request(
            "error",
            false,
            true,
            Some("The session ended before the answer reached it."),
        ),
    );
    s.row(
        "parts",
        [
            cell("needs_dot", permission::needs_dot(p)),
            cell(
                "remember_rule",
                div().w(px(320.)).child(permission::remember_rule(
                    "Always allow cargo test".into(),
                    "In ~/code/nexus, for this session",
                    answer_button("remember", "Allow always", false, true, p),
                    p,
                )),
            ),
        ],
    );
}

pub fn dock_card(s: &mut Sheet, window: &mut Window, cx: &mut Context<Stage>) {
    let p = s.palette();
    let reason = s.keep("reason", || {
        cx.new(|cx| InputState::new(window, cx).placeholder("Tell it why (optional)"))
    });
    s.block(
        "card with an answer",
        card(p)
            .w(px(WIDTH))
            .child(card_head(
                Lucide::Map,
                "Plan ready: move the gallery into its own crate".into(),
                p,
            ))
            .child(
                div()
                    .text_color(p.muted)
                    .child("Three steps, about ten files. Nothing runs until you approve."),
            )
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(reason_field(&reason, p))
                    .child(answer_button("keep", "Keep planning", false, true, p))
                    .child(answer_button("approve", "Approve", true, true, p)),
            ),
    );
    s.block(
        "receipt rows",
        v_flex()
            .w(px(WIDTH))
            .child(receipt_row(
                0,
                "Which branch?",
                Some("estevao/gpui-devloop".into()),
                true,
                p,
            ))
            .child(receipt_row(1, "Open as draft?", Some("Yes".into()), true, p))
            .child(receipt_row(2, "Who reviews it?", None, true, p)),
    );
}

pub fn fold_rows(s: &mut Sheet, _: &mut Window, _: &mut Context<Stage>) {
    let p = s.palette();
    s.block(
        "head_row",
        v_flex()
            .w(px(WIDTH))
            .child(head_row("story", 1, "Read 4 files", Some("2.1 s"), false, 0, p))
            .child(head_row("story", 2, "Edited buttons.rs", Some("+12 −3"), true, 0, p))
            .child(head_row("story", 3, "Ran cargo test", None, false, 1, p))
            .child(earlier_row("story", 4, 7, p)),
    );
    s.block(
        "thought",
        v_flex()
            .w(px(WIDTH))
            .gap(px(6.))
            .child(thought_head("story", 5, Some(3200), false, p))
            .child(thought_head("story", 6, Some(1400), true, p))
            .child(thought_box(p).child(thought_body(
                "The button's hover fill and its pressed dip should come from the palette, so the dark theme \
                 reads the same. Check `thumb` first.",
                p,
            ))),
    );
    s.row(
        "tool icons",
        ["Bash", "Read", "Edit", "Grep", "WebFetch"]
            .map(|tool| cell(tool, glyph(nexus_desktop_ui::fold_rows::tool_icon(tool), p.icon))),
    );
}

pub fn settings_fields(s: &mut Sheet, window: &mut Window, cx: &mut Context<Stage>) {
    let p = s.palette();
    let fields = s.keep("fields", || SettingsFields::new(window, ScrollHandle::new()));
    let row = |title: &str, about: &str| {
        h_flex()
            .w_full()
            .justify_between()
            .gap(px(16.))
            .px(px(12.))
            .py(px(10.))
            .child(
                v_flex()
                    .min_w(px(0.))
                    .child(div().text_size(px(14.)).child(title.to_string()))
                    .child(div().text_size(px(12.)).text_color(p.muted).child(about.to_string())),
            )
            .child(nexus_desktop_ui::buttons::button(
                SharedString::from(title.to_string()),
                "Change",
                p,
            ))
    };
    // Replay plays the found mark: the mark a search result's row draws when Settings jumps to it.
    let seen = s.keep("seen", || std::rc::Rc::new(std::cell::Cell::new(0_u64)));
    if seen.get() != s.replay() {
        seen.set(s.replay());
        fields.request("theme");
    }
    s.block(
        "rows (Replay plays the found mark on the first)",
        v_flex()
            .w(px(WIDTH))
            .gap(px(4.))
            .child(fields.field("theme", row("Theme", "Light, dark, or the system's"), None, cx))
            .child(fields.field(
                "long",
                row(
                    "Keep agents running when Nexus quits, so a long task finishes while the window is closed",
                    "Agents keep their machine awake until they finish",
                ),
                None,
                cx,
            )),
    );
}
