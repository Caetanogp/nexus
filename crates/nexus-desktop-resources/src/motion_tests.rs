//! The page's motion and its light theme (boards X1, X2 and S1-light): the sheet and the bulk bar fade out before
//! they leave, less motion takes them away at once, and the page draws in light from the same tokens.

use gpui_kit::{Entity, Focusable as _, Modifiers, TestAppContext, VisualTestContext};
use nexus_desktop_ui::motion;
use nexus_desktop_ui::palette::{Palette, Theme, ThemeChoice};

use crate::page::{ResourcesPage, Tab};
use crate::page_tests::open;
use crate::test_host::{FakeHost, session};

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

fn focus(page: &Entity<ResourcesPage>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let focus = page.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
}

fn host() -> std::rc::Rc<FakeHost> {
    FakeHost::with(vec![session("a", true, true, true), session("b", false, true, true)])
}

#[gpui_kit::test]
fn the_sheet_fades_out_before_it_leaves(cx: &mut TestAppContext) {
    let (page, mut cx) = open(host(), Tab::Sessions, cx);
    click(&mut cx, "resources-session-b");
    focus(&page, &mut cx);
    cx.simulate_keystrokes("escape");
    assert!(cx.debug_bounds("resources-sheet").is_none());
    assert!(
        cx.debug_bounds("resources-sheet-leaving").is_some(),
        "it slides and fades out first"
    );
    cx.executor().advance_clock(crate::sheet::SHEET_MOTION);
    cx.run_until_parked();
    assert!(cx.debug_bounds("resources-sheet-leaving").is_none());
}

#[gpui_kit::test]
fn the_bulk_bar_fades_out_and_less_motion_skips_it(cx: &mut TestAppContext) {
    let (page, mut cx) = open(host(), Tab::Sessions, cx);
    click(&mut cx, "resources-check-a");
    click(&mut cx, "resources-bulk-clear");
    assert!(cx.debug_bounds("resources-bulk-leaving").is_some());
    cx.executor().advance_clock(motion::UI_EXIT);
    cx.run_until_parked();
    assert!(cx.debug_bounds("resources-bulk-leaving").is_none());

    cx.update(|_, cx| cx.set_reduce_motion(true));
    click(&mut cx, "resources-check-a");
    click(&mut cx, "resources-bulk-clear");
    assert!(
        cx.debug_bounds("resources-bulk-leaving").is_none(),
        "less motion: no exit"
    );
    page.read_with(&cx, |page, _| assert!(page.bar_leaving.is_none()));
}

#[gpui_kit::test]
fn the_page_draws_in_light(cx: &mut TestAppContext) {
    let (_page, mut cx) = open(host(), Tab::Sessions, cx);
    cx.update(|window, cx| {
        cx.set_global(Theme(Palette::for_choice(
            ThemeChoice::Light,
            gpui_kit::WindowAppearance::Light,
        )));
        window.refresh();
    });
    cx.run_until_parked();
    for selector in ["resources-page", "resources-sessions-list", "resources-session-a"] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector} is drawn in light");
    }
}
