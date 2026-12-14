// Not `super::*`: that brings GPUI's `test` macro in over the standard one.
use super::{WhereLook, render_where_line};
use crate::menus::LaunchMenu;
use crate::test_host::FakeHost;
use core::prelude::v1::test;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::prelude::*;
use gpui_kit::*;

fn look(plain: bool) -> WhereLook {
    WhereLook {
        plain,
        project: "nexus".into(),
        short_project: false,
        section: None,
        machine: Some((Lucide::Laptop, "This Mac".into())),
        machine_icon_only: false,
        control_reason: None,
        workspace: (!plain).then(|| (Lucide::Folder, "Project folder".into())),
        measure: None,
        frosted: false,
    }
}

fn project_line(host: &FakeHost, cx: &mut Context<FakeHost>) -> AnyElement {
    div()
        .w(px(600.))
        .child(render_where_line(host, look(false), FakeHost::palette(), cx))
        .into_any_element()
}

fn plain_line(host: &FakeHost, cx: &mut Context<FakeHost>) -> AnyElement {
    let mut look = look(true);
    look.control_reason = Some("Another window controls this computer");
    div()
        .w(px(600.))
        .child(render_where_line(host, look, FakeHost::palette(), cx))
        .into_any_element()
}

#[gpui_kit::test]
fn each_chip_opens_its_own_menu_and_the_window_draws_its_body(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|_, _| FakeHost::showing(project_line));
    for (chip, menu, body) in [
        ("launch-project", LaunchMenu::Project, "body-Project"),
        ("launch-machine", LaunchMenu::Machine, "body-Machine"),
        ("launch-workspace", LaunchMenu::Workspace, "body-Workspace"),
    ] {
        view.update(cx, |host, _| host.open = None);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let at = cx.debug_bounds(chip).unwrap_or_else(|| panic!("no {chip}")).center();
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        view.read_with(cx, |host, _| assert_eq!(host.open, Some(menu), "{chip}"));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.debug_bounds(body).is_some(), "{body} is drawn");
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    }
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(
        cx.debug_bounds("launch-branch").is_none(),
        "a project has its own branch"
    );
}

#[gpui_kit::test]
fn no_project_reads_no_branch_and_names_why_this_computer_waits(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_, cx) = cx.add_window_view(|_, _| FakeHost::showing(plain_line));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("launch-branch").is_some());
    assert!(cx.debug_bounds("launch-local-machine").is_some());
    assert!(cx.debug_bounds("launch-workspace").is_none());
}
