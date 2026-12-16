//! A project just made stays the one picked in the sidebar only until a session opens: then the session's row is the
//! one filled, not the project's head as well.
use super::{BackendProbe, View, fixture};
use gpui_kit::TestAppContext;

#[gpui_kit::test]
fn opening_a_session_unpicks_the_project_just_made(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .org_scope
            .projects_mode
            .update(cx, |mode, _| mode.set_made(Some("gw:nexus".into())));
        workspace.set_view(View::NewCode, cx);
        assert_eq!(
            workspace.org_scope.projects_mode.read(cx).made(),
            Some("gw:nexus"),
            "New session in it keeps the project picked"
        );
        let view = crate::workspace::code_view::new_code_view("session-1".into(), window, cx);
        workspace.set_view(View::Code(view), cx);
        assert_eq!(
            workspace.org_scope.projects_mode.read(cx).made(),
            None,
            "the open session is the one picked"
        );
    });
}
