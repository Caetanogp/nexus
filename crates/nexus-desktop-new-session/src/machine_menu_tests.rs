// Not `super::*`: that brings GPUI's `test` macro in over the standard one.
use super::{MachineMenu, MachinePick, RunningRow, ServerRow, render_machine_menu};
use crate::place::RunPlace;
use crate::test_host::FakeHost;
use core::prelude::v1::test;
use gpui_kit::prelude::*;
use gpui_kit::*;

fn server(id: &str) -> ServerRow {
    ServerRow {
        id: id.into(),
        name: format!("{id} box"),
        hint: "Online · me@box".into(),
    }
}

fn menu() -> MachineMenu {
    MachineMenu {
        servers: vec![server("s1"), server("s2")],
        running: vec![RunningRow {
            machine: "cm_1".into(),
            session: "Report the hostname".into(),
        }],
        ..MachineMenu::default()
    }
}

#[test]
fn the_default_row_is_checked_instead_of_cloud() {
    let cloud = MachineMenu {
        place: RunPlace::Cloud,
        ..menu()
    };
    assert!(cloud.cloud_picked());
    let following = MachineMenu {
        following: true,
        ..cloud
    };
    assert!(!following.cloud_picked());
}

fn shows(cloud_closed: Option<&'static str>) -> FakeHost {
    FakeHost::showing(if cloud_closed.is_some() { closed } else { open })
}

fn open(host: &FakeHost, cx: &mut Context<FakeHost>) -> AnyElement {
    render_machine_menu(host, &menu(), None, FakeHost::palette(), cx)
}

fn closed(host: &FakeHost, cx: &mut Context<FakeHost>) -> AnyElement {
    let menu = MachineMenu {
        cloud_closed: Some("Cloud machines are paused"),
        ..menu()
    };
    render_machine_menu(host, &menu, None, FakeHost::palette(), cx)
}

#[gpui_kit::test]
fn each_row_asks_the_host_for_its_pick(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|_, _| shows(None));
    for (selector, pick) in [
        ("launch-machine-here", MachinePick::Here),
        ("launch-machine-cloud", MachinePick::Cloud),
        ("launch-machine-s2", MachinePick::Server("s2".into())),
        ("launch-running-cm_1", MachinePick::Running("cm_1".into())),
        ("launch-add-server", MachinePick::AddServer),
    ] {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let row = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"))
            .center();
        cx.simulate_click(row, Modifiers::none());
        view.read_with(cx, |host, _| assert_eq!(host.machine_picks.last(), Some(&pick)));
    }
}

#[gpui_kit::test]
fn closed_cloud_is_drawn_inert_with_why(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|_, _| shows(Some("paused")));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("launch-machine-cloud").is_none());
    assert!(
        cx.debug_bounds("launch-machine-cloud-reason").is_some(),
        "the reason shows"
    );
    let row = cx
        .debug_bounds("launch-machine-cloud-off")
        .expect("the greyed row")
        .center();
    cx.simulate_click(row, Modifiers::none());
    view.read_with(cx, |host, _| assert!(host.machine_picks.is_empty(), "no pick"));
}
