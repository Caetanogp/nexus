//! Each session keeps its own Artifacts tab (`artifact_slots.rs`): switching sessions shows the session's artifact,
//! not the last one opened anywhere.

use gpui_kit::{Entity, TestAppContext, VisualTestContext};

use super::code_view::CodeView;
use super::machine_source::MachineSource;
use super::{View, Workspace};
use crate::gateway::ChatText;

fn workspace(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let gateway = crate::gateway::Gateway::for_view_test(crate::code_run::runtime());
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    let gateway: std::sync::Arc<dyn crate::backend::Backend> = std::sync::Arc::new(gateway);
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        Workspace::with_machine_source(gateway, events, arrivals, false, MachineSource::isolated(), window, cx)
    });
    workspace.update(cx, |workspace, _| workspace.auth = crate::workspace::Auth::SignedIn);
    (workspace, cx)
}

/// Show session `id`, as the sidebar does, and let the Workbench follow it.
fn show_session(workspace: &Entity<Workspace>, id: &str, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.view = View::Code(CodeView::new(id.into(), window, cx));
        workspace.sync_side(window, cx);
    });
}

fn chat(title: &str) -> ChatText {
    ChatText {
        title: title.into(),
        markdown: format!("# {title}"),
        path: format!("/artifacts/{title}"),
    }
}

fn shown(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    workspace.read_with(cx, |workspace, _| workspace.shown_artifact_title().map(str::to_string))
}

#[gpui_kit::test]
fn each_session_shows_its_own_artifact(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    show_session(&workspace, "a", cx);
    workspace.update(cx, |workspace, cx| workspace.open_chat_text(chat("A's"), cx));
    assert_eq!(shown(&workspace, cx).as_deref(), Some("A's"));

    // B never opened one: its tab is empty, not A's.
    show_session(&workspace, "b", cx);
    assert_eq!(shown(&workspace, cx), None, "B does not show A's artifact");

    workspace.update(cx, |workspace, cx| workspace.open_chat_text(chat("B's"), cx));
    show_session(&workspace, "a", cx);
    assert_eq!(shown(&workspace, cx).as_deref(), Some("A's"), "A gets its own back");
    show_session(&workspace, "b", cx);
    assert_eq!(shown(&workspace, cx).as_deref(), Some("B's"), "and B its own");
}

#[gpui_kit::test]
fn an_artifact_that_arrives_after_the_person_left_waits_in_its_session(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    show_session(&workspace, "a", cx);
    workspace.update(cx, |workspace, _| {
        workspace.artifact_requested("/artifacts/A's".into());
    });
    show_session(&workspace, "b", cx);
    workspace.update(cx, |workspace, cx| workspace.chat_text_arrived(chat("A's"), cx));
    assert_eq!(shown(&workspace, cx), None, "it does not land in B");

    show_session(&workspace, "a", cx);
    assert_eq!(
        shown(&workspace, cx).as_deref(),
        Some("A's"),
        "it shows once the person is back in A"
    );
}
