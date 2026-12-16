//! Bulk selection over a fake host (board S3): boxes, Shift-click, the bar's actions, ✕ and Esc.

use gpui_kit::{Focusable as _, Modifiers, TestAppContext, VisualTestContext};
use nexus_desktop_ui::frost::Transparency;
use nexus_desktop_ui::palette::Palette;

use crate::bulk::mark_ink;
use crate::page::Tab;
use crate::page_tests::open;
use crate::test_host::{FakeHost, session};

fn click(cx: &mut VisualTestContext, selector: &'static str, modifiers: Modifiers) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), modifiers);
    cx.run_until_parked();
}

fn rows() -> std::rc::Rc<FakeHost> {
    let mut work = session("a", true, true, true);
    work.updated_at = 3;
    let mut loaded = session("b", false, true, true);
    loaded.updated_at = 2;
    let mut old = session("c", false, false, true);
    old.updated_at = 1;
    FakeHost::with(vec![work, loaded, old])
}

#[gpui_kit::test]
fn picking_rows_shows_the_bar_and_stop_stops_only_live_ones(cx: &mut TestAppContext) {
    let host = rows();
    let (page, mut cx) = open(host.clone(), Tab::Sessions, cx);
    assert!(cx.debug_bounds("resources-bulk").is_none());
    click(&mut cx, "resources-check-all", Modifiers::none());
    page.read_with(&cx, |page, _| assert_eq!(page.sessions_ui.selection.picked.len(), 3));
    assert!(cx.debug_bounds("resources-bulk").is_some());
    click(&mut cx, "resources-bulk-stop", Modifiers::none());
    let mut asked = host.asked();
    asked.sort();
    assert_eq!(asked, vec!["stop a".to_string(), "stop b".to_string()]);
    assert!(
        cx.debug_bounds("resources-bulk").is_none(),
        "the bar leaves once it acted"
    );
}

#[gpui_kit::test]
fn shift_click_ranges_and_esc_clears(cx: &mut TestAppContext) {
    let (page, mut cx) = open(rows(), Tab::Sessions, cx);
    // Sorted by memory, all zero here: the order is the list's.
    click(&mut cx, "resources-check-a", Modifiers::none());
    click(&mut cx, "resources-check-c", Modifiers::shift());
    page.read_with(&cx, |page, _| assert_eq!(page.sessions_ui.selection.picked.len(), 3));
    cx.update(|window, cx| {
        let focus = page.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
    cx.simulate_keystrokes("escape");
    page.read_with(&cx, |page, _| assert!(page.sessions_ui.selection.is_empty()));
}

#[gpui_kit::test]
fn a_filter_drops_hidden_rows_from_the_pick_so_stop_spares_them(cx: &mut TestAppContext) {
    let host = rows();
    let (page, mut cx) = open(host.clone(), Tab::Sessions, cx);
    click(&mut cx, "resources-check-all", Modifiers::none());
    page.read_with(&cx, |page, _| assert_eq!(page.sessions_ui.selection.picked.len(), 3));
    // Only `a` works: `b` (loaded) and `c` (stopped) leave the view, and so the pick.
    click(&mut cx, "resources-filter-Working", Modifiers::none());
    page.read_with(&cx, |page, _| {
        let picked: Vec<&str> = page.sessions_ui.selection.picked.iter().map(String::as_str).collect();
        assert_eq!(picked, vec!["a"]);
    });
    click(&mut cx, "resources-bulk-stop", Modifiers::none());
    assert_eq!(
        host.asked(),
        vec!["stop a".to_string()],
        "a hidden row is never stopped"
    );
}

#[gpui_kit::test]
fn find_text_drops_hidden_rows_from_the_pick(cx: &mut TestAppContext) {
    let host = rows();
    let (page, mut cx) = open(host.clone(), Tab::Sessions, cx);
    click(&mut cx, "resources-check-all", Modifiers::none());
    page.update(&mut cx, |page, cx| {
        // What the find input's change handler does.
        page.sessions_ui.find_text = "Session b".into();
        page.recompute_sessions(cx);
        cx.notify();
    });
    cx.run_until_parked();
    page.read_with(&cx, |page, _| {
        let picked: Vec<&str> = page.sessions_ui.selection.picked.iter().map(String::as_str).collect();
        assert_eq!(picked, vec!["b"]);
    });
    click(&mut cx, "resources-bulk-archive", Modifiers::none());
    assert_eq!(
        host.asked(),
        vec!["archive b".to_string()],
        "a hidden row is never archived"
    );
}

#[gpui_kit::test]
fn the_bars_x_clears_and_archive_archives(cx: &mut TestAppContext) {
    let host = rows();
    let (page, mut cx) = open(host.clone(), Tab::Sessions, cx);
    click(&mut cx, "resources-check-b", Modifiers::none());
    click(&mut cx, "resources-bulk-clear", Modifiers::none());
    page.read_with(&cx, |page, _| assert!(page.sessions_ui.selection.is_empty()));
    click(&mut cx, "resources-check-c", Modifiers::none());
    click(&mut cx, "resources-bulk-archive", Modifiers::none());
    assert_eq!(host.asked(), vec!["archive c".to_string()]);
}

#[test]
fn the_box_mark_reads_on_its_fill_at_every_transparency() {
    for dark in [false, true] {
        for level in Transparency::ALL {
            let palette = Palette::solid_for(dark).frosted(level);
            let mark = mark_ink(palette);
            assert_eq!(mark.a, 1., "dark {dark}, {level:?}: the mark is see-through");
            assert!(
                (mark.l - palette.strong.l).abs() > 0.8,
                "dark {dark}, {level:?}: the mark fades into the fill"
            );
        }
    }
}
