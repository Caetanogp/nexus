//! Buttons, badges and glyphs (`buttons.rs`, `card_buttons.rs`, `badge.rs`).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::badge::badge;
use nexus_desktop_ui::buttons::{
    button, ghost_button, glyph, permission_button, primary_button, small_icon_button, status_glyph, write_button,
};
use nexus_desktop_ui::card_buttons::{answer_button, text_button};
use nexus_desktop_ui::tooltip::Tip as _;

use crate::sheet::{Sheet, cell};
use crate::stage::Stage;

const LONG: &str = "Continue with the whole migration plan, then open a pull request";

pub fn buttons(s: &mut Sheet, _: &mut Window, _: &mut Context<Stage>) {
    let p = s.palette();
    s.states("primary_button", |id| primary_button(id, "Save", p).into_any_element());
    s.states("button", |id| button(id, "Cancel", p).into_any_element());
    s.states("ghost_button", |id| ghost_button(id, "Remove", p).into_any_element());
    s.states("permission_button: primary", |id| {
        permission_button(id, "Allow", true, true, p).into_any_element()
    });
    s.states("permission_button", |id| {
        permission_button(id, "Deny", false, true, p).into_any_element()
    });
    s.row(
        "disabled and long text",
        [
            cell(
                "permission_button off",
                permission_button("pb-off", "Allow", true, false, p),
            ),
            cell(
                "answer_button off",
                answer_button("ab-off", "Approve plan", true, false, p),
            ),
            cell(
                "write_button off, with a reason",
                write_button("wb-off", false, false, Some("Type a title first"), p),
            ),
            cell("write_button busy", write_button("wb-busy", true, true, None, p)),
            cell(
                "long label",
                div().max_w(px(260.)).child(button("long", LONG, p).truncate()),
            ),
        ],
    );
}

pub fn small_buttons(s: &mut Sheet, _: &mut Window, _: &mut Context<Stage>) {
    let p = s.palette();
    s.states("answer_button: primary", |id| {
        answer_button(id, "Approve", true, true, p).into_any_element()
    });
    s.states("answer_button", |id| {
        answer_button(id, "Keep planning", false, true, p).into_any_element()
    });
    s.states("text_button", |id| text_button(id, "Edit", true, p).into_any_element());
    s.states("small_icon_button", |id| {
        small_icon_button(id, Lucide::Close, p)
            .tip_icon("Remove from queue")
            .into_any_element()
    });
    s.row(
        "write_button",
        [cell("rest", write_button("write", false, true, None, p))],
    );
}

pub fn badge_and_glyphs(s: &mut Sheet, _: &mut Window, _: &mut Context<Stage>) {
    let p = s.palette();
    s.row(
        "badge",
        [
            cell("short", badge("Owner", p)),
            cell("status", badge("Draft", p)),
            cell("long text", div().max_w(px(160.)).child(badge(LONG, p).truncate())),
        ],
    );
    s.row(
        "glyph",
        [
            cell("icon", glyph(Lucide::Folder, p.icon)),
            cell("muted", glyph(Lucide::GitBranch, p.muted)),
            cell("destructive", glyph(Lucide::CircleX, p.destructive)),
        ],
    );
    let loader = s.id("loader");
    s.row(
        "status_glyph",
        [
            cell(
                "still",
                status_glyph("done", Lucide::CircleCheck, p.foreground, px(16.)),
            ),
            cell(
                "loading (turns)",
                status_glyph(loader, Lucide::LoaderCircle, p.muted, px(16.)),
            ),
            cell(
                "beside text",
                h_flex()
                    .gap(px(6.))
                    .child(status_glyph("row", Lucide::CircleCheck, p.muted, px(14.)))
                    .child(div().text_color(p.muted).child("Checks passed")),
            ),
        ],
    );
}
