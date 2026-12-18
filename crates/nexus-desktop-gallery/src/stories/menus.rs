//! Menus and tooltips (`menu.rs`, `tooltip.rs`).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::menu::{
    glass_menu_box, menu_box, menu_divider, menu_label, menu_row, menu_row_marked, menu_row_still,
};
use nexus_desktop_ui::palette::Palette;
use nexus_desktop_ui::tooltip::Tip as _;

use crate::sheet::{Probe, Sheet, cell};
use crate::stage::Stage;

fn rows(prefix: &str, p: Palette) -> Vec<AnyElement> {
    let id = |name: &str| SharedString::from(format!("{prefix}-{name}"));
    vec![
        menu_label("Model", p).into_any_element(),
        menu_row(id("opus"), "Opus".into(), Some("Most capable".into()), true, p).into_any_element(),
        menu_row(id("sonnet"), "Sonnet".into(), Some("Fast and capable".into()), false, p).into_any_element(),
        menu_row_marked(
            id("marked"),
            "With a mark".into(),
            None,
            false,
            Some(glyph(Lucide::Sparkles, p.icon).into_any_element()),
            p,
        )
        .into_any_element(),
        menu_divider(p).into_any_element(),
        menu_row_still(
            id("still"),
            "Unavailable".into(),
            Some("Needs a paid plan".into()),
            false,
            p,
        )
        .opacity(nexus_desktop_ui::menu::UNAVAILABLE)
        .into_any_element(),
        menu_row(
            id("long"),
            "A model with a very long name that has to wrap inside the menu".into(),
            Some("Its hint is long too, and wraps under the name in the muted ink".into()),
            false,
            p,
        )
        .into_any_element(),
    ]
}

pub fn menu(s: &mut Sheet, _: &mut Window, _: &mut Context<Stage>) {
    let p = s.palette();
    s.row(
        "menu_box",
        [
            cell("open", menu_box("menu", 260., p).children(rows("menu", p))),
            cell(
                "glass_menu_box",
                glass_menu_box("glass", 260., p).children(rows("glass", p)),
            ),
        ],
    );
    s.row(
        "menu_row",
        [
            cell("rest", menu_row("r-rest", "Sonnet".into(), None, false, p).w(px(220.))),
            cell(
                "hover",
                menu_row("r-hover", "Sonnet".into(), None, false, p).w(px(220.)),
            )
            .probe(Probe::Hover),
            cell(
                "picked",
                menu_row("r-picked", "Sonnet".into(), None, true, p).w(px(220.)),
            ),
        ],
    );
}

pub fn tooltip(s: &mut Sheet, window: &mut Window, cx: &mut Context<Stage>) {
    let p = s.palette();
    // A tooltip draws in a layer over the window when the pointer rests. Here it is drawn in place, as it looks.
    let short = Tooltip::new("Files").build(window, cx);
    let key = Keystroke::parse("ctrl-2").ok().map(gpui_kit::component::kbd::Kbd::new);
    let keys = Tooltip::new("Files").key_binding(key).build(window, cx);
    let long =
        Tooltip::new("Draft: the agent wrote this and has not sent it, so it shows only to you").build(window, cx);
    s.row(
        "drawn in place",
        [cell("icon", short), cell("with its key", keys), cell("long text", long)],
    );
    s.row(
        "on a control (hover in the window)",
        [cell(
            "tip_icon",
            nexus_desktop_ui::buttons::small_icon_button("tip", Lucide::Folder, p).tip_icon("Files"),
        )],
    );
}
