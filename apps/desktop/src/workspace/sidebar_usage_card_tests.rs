//! The usage card's view outlives a quit: a window made after the person switched the card shows the view they
//! picked, not the default.

use gpui_kit::{Entity, Task, TestAppContext, VisualTestContext};
use nexus_desktop_sidebar::usage_card::CardView;

use crate::paths::IsolatedAppSettings;
use crate::workspace::{Auth, Workspace};

fn window(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    let (gateway, _gateway_events) = crate::gateway::Gateway::start();
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            std::sync::Arc::new(gateway),
            events,
            arrivals,
            false,
            crate::workspace::machine_source::MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = Task::ready(());
        workspace
    });
    workspace.update(cx, |workspace, cx| {
        workspace.auth = Auth::SignedIn;
        cx.notify();
    });
    cx.run_until_parked();
    (workspace, cx)
}

#[gpui_kit::test]
fn a_new_window_shows_the_usage_view_the_person_picked_last(cx: &mut TestAppContext) {
    let _settings = IsolatedAppSettings::new();
    cx.update(gpui_kit::init);
    {
        let (workspace, cx) = window(cx);
        let shown = workspace.read_with(cx, |workspace, cx| workspace.usage_card_view(cx));
        assert_eq!(
            shown,
            CardView::Nexus,
            "no session runs on a plan, so Nexus usage shows first"
        );
        workspace.update(cx, |workspace, cx| workspace.switch_usage_card(shown, cx));
        cx.run_until_parked();
    }

    let (workspace, cx) = window(cx);
    let shown = workspace.read_with(cx, |workspace, cx| workspace.usage_card_view(cx));
    assert_eq!(shown, CardView::Plans);
}
