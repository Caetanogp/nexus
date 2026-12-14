//! A New session opened before the Code list's first read settles its row when that read lands, not when the window
//! draws (`settle_new_session`).
use super::CodeForm;
use crate::workspace::{Auth, View, Workspace, machine_source::MachineSource};
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use std::sync::Arc;

fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let gateway = crate::gateway::Gateway::for_view_test(crate::code_run::runtime());
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        // Native file watchers can wake GPUI from an OS thread when other store tests write.
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace
    });
    workspace.update_in(cx, |workspace, _, _| {
        workspace.code_form = CodeForm::default();
        workspace.code_form.org = None;
        workspace.auth = Auth::SignedIn;
    });
    (workspace, cx)
}

#[gpui_kit::test]
fn a_new_session_opened_before_the_first_read_settles_when_the_read_lands(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    workspace.update(cx, |workspace, cx| {
        workspace.code_scope = Some("scope".into());
        workspace.code_list.loaded = false;
        workspace.new_session_unsettled = true;
        workspace.view = View::NewCode;
        workspace.cloud_ui.on = false;
        // Opened as a project session; with no project on this computer it settles on No project.
        workspace.code_form.plain = false;
        workspace.refresh_code_overview(cx);
    });
    cx.executor().run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.code_list.loaded, "the read landed");
        assert!(!workspace.new_session_unsettled, "the read settled the New session");
        assert!(
            workspace.code_form.plain,
            "no project here: New session opens with No project"
        );
    });
}
