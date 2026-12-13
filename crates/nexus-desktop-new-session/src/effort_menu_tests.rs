// Not `super::*`: that brings GPUI's `test` macro in over the standard one.
use super::{pick_effort, render_effort_menu};
use crate::test_host::FakeHost;
use core::prelude::v1::test;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::event::Effort;

fn effort_menu(host: &FakeHost, cx: &mut Context<FakeHost>) -> AnyElement {
    let efforts = [(Effort::Low, "Low"), (Effort::High, "High")];
    render_effort_menu(host, &efforts, FakeHost::palette(), cx)
}

#[gpui_kit::test]
fn the_menu_draws_in_the_hosts_box(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_, cx) = cx.add_window_view(|_, _| FakeHost::showing(effort_menu));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let menu = cx.debug_bounds("launch-effort-menu").expect("the host's box is drawn");
    assert_eq!(menu.size.width, px(240.));
}

#[gpui_kit::test]
fn a_pick_sets_the_effort_remembers_the_model_and_closes_the_menu(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (host, cx) = cx.add_window_view(|_, _| FakeHost::default());
    host.update(cx, |host, cx| pick_effort(host, Some(Effort::High), cx));
    host.read_with(cx, |host, _| {
        assert_eq!(host.form.effort, Some(Effort::High));
        assert!(
            host.form.pick_revisions.models.contains_key(&host.form.agent),
            "the pick counts as a model pick"
        );
        assert_eq!(host.closed, 1);
    });
    host.update(cx, |host, cx| pick_effort(host, None, cx));
    host.read_with(cx, |host, _| {
        assert_eq!(host.form.effort, None, "Default clears the effort");
        assert_eq!(host.closed, 2);
    });
}
