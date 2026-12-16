//! The sign-in page's own view (`sign_in_view.rs`) asks the window with `SignInEvent`, and owns the sidebar's
//! collapse onto it.

use super::*;
use crate::workspace::sign_in_view::SignInEvent;

#[gpui_kit::test]
fn the_sign_in_pages_own_events_reach_the_window(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    let view = workspace.update(cx, |workspace, cx| {
        workspace.auth = Auth::SignedOut {
            error: Some("Sign-in was denied.".into()),
        };
        workspace.collapse_to_sign_in(cx);
        workspace.sign_in.view.clone()
    });
    // The sidebar collapses onto the page, a new run each time the page arrives.
    let first = view
        .read_with(cx, |view, _| view.collapse())
        .expect("the collapse runs");
    workspace.update(cx, |workspace, cx| workspace.collapse_to_sign_in(cx));
    assert_eq!(view.read_with(cx, |view, _| view.collapse()), Some(first + 1));

    // Switching between the browser and a key clears the error about the other way.
    view.update(cx, |_, cx| cx.emit(SignInEvent::Switched));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert!(matches!(workspace.auth, Auth::SignedOut { error: None }))
    });

    // Sign in: the window starts the browser's sign-in.
    view.update(cx, |view, cx| {
        view.use_browser();
        cx.emit(SignInEvent::Submit)
    });
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| assert!(matches!(workspace.auth, Auth::Checking)));
    assert!(backend.calls.lock().unwrap().contains(&"sign_in"));

    // Cancel: the window stops it.
    view.update(cx, |_, cx| cx.emit(SignInEvent::Cancel));
    cx.run_until_parked();
    assert!(backend.calls.lock().unwrap().contains(&"cancel_sign_in"));

    // Signed in: the collapse is over.
    workspace.update(cx, |workspace, cx| {
        let before = std::mem::replace(&mut workspace.auth, Auth::SignedIn);
        workspace.auth_moved(&before, cx);
    });
    assert_eq!(view.read_with(cx, |view, _| view.collapse()), None);
}
