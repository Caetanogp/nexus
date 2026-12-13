// Not `super::*`: that brings GPUI's `test` macro in over the standard one.
use super::render_section_chip;
use crate::menu_side::Side;
use crate::menus::LaunchMenu;
use crate::test_host::FakeHost;
use core::prelude::v1::test;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_sidebar::project_groups::Section;

fn section_chip(host: &FakeHost, cx: &mut Context<FakeHost>) -> AnyElement {
    render_section_chip(host, "nexus".into(), Side::BELOW, false, false, FakeHost::palette(), cx)
}

fn host() -> FakeHost {
    let mut host = FakeHost::showing(section_chip);
    host.sections = vec![Section {
        id: "week".into(),
        name: "This week".into(),
    }];
    host
}

#[gpui_kit::test]
fn the_chip_opens_its_menu_in_the_hosts_box(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|_, _| host());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("launch-section").is_some(), "the chip is drawn");
    assert!(cx.debug_bounds("launch-section-menu").is_none(), "closed at first");

    let chip = cx.debug_bounds("launch-section").expect("the chip").center();
    cx.simulate_mouse_down(chip, MouseButton::Left, Modifiers::none());
    view.read_with(cx, |host, _| assert_eq!(host.open, Some(LaunchMenu::Section)));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("launch-section-menu").is_some(), "the menu is drawn");
}

#[gpui_kit::test]
fn a_row_picks_its_section_and_new_section_asks_the_host(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|_, _| {
        let mut host = host();
        host.open = Some(LaunchMenu::Section);
        host
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let row = cx
        .debug_bounds("launch-section-week")
        .expect("the section's row")
        .center();
    cx.simulate_click(row, Modifiers::none());
    view.read_with(cx, |host, _| {
        assert_eq!(host.pending.as_deref(), Some("week"));
        assert_eq!(host.open, None, "a pick closes the menu");
    });

    view.update(cx, |host, _| host.open = Some(LaunchMenu::Section));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let new = cx
        .debug_bounds("launch-section-new")
        .expect("the New section row")
        .center();
    cx.simulate_click(new, Modifiers::none());
    view.read_with(cx, |host, _| assert_eq!(host.new_sections, 1));
}
