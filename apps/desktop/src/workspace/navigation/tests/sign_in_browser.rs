//! A first sign-in whose browser does not open: the page keeps the code and its link, says the browser did not open,
//! and lets the person try again or stop. The opener is a fake (`external_link::Opener`), so no browser starts.

use std::sync::Mutex;

use super::*;
use crate::external_link::Opener;
use crate::workspace::sign_in_view::{Browser, SignInEvent};

const LINK: &str = "https://ui.test/app/device?code=ABCD-EFGH";

/// An opener that records each link and answers from `answers` in turn (the last one repeats).
fn opener(cx: &mut VisualTestContext, answers: Vec<Result<(), String>>) -> Arc<Mutex<Vec<String>>> {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    let answers = Mutex::new(answers);
    cx.update(|_, cx| {
        cx.set_global(Opener(Arc::new(move |link: &str| {
            seen.lock().unwrap().push(link.to_string());
            let mut answers = answers.lock().unwrap();
            if answers.len() > 1 {
                answers.remove(0)
            } else {
                answers[0].clone()
            }
        })))
    });
    asked
}

/// A signed-out window that asked for a code and got one.
fn waiting<'a>(cx: &'a mut TestAppContext, backend: &BackendProbe) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    *backend.marker.lock().unwrap() = None;
    let (workspace, cx) = fixture(cx, backend);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.auth = Auth::SignedOut { error: None };
        workspace.submit_browser_sign_in(window, cx);
        assert!(matches!(workspace.auth, Auth::Checking));
    });
    (workspace, cx)
}

fn code_arrives(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.handle(
            Event::SignInCode {
                cancelled: Default::default(),
                user_code: "ABCD-EFGH".into(),
                link: LINK.into(),
                expires_in: 600.,
            },
            window,
            cx,
        );
    });
    cx.run_until_parked();
}

fn browser(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Browser {
    workspace.read_with(cx, |workspace, cx| {
        workspace.sign_in.view.read(cx).browser(&LINK.into())
    })
}

#[gpui_kit::test]
fn a_browser_that_does_not_open_leaves_the_code_and_its_link_and_says_so(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = waiting(cx, &backend);
    let asked = opener(cx, vec![Err("xdg-open is not installed".into())]);
    code_arrives(&workspace, cx);
    assert_eq!(*asked.lock().unwrap(), [LINK]);
    assert_eq!(browser(&workspace, cx), Browser::Failed);
    workspace.read_with(cx, |workspace, _| {
        assert!(
            matches!(&workspace.auth, Auth::Waiting { user_code, link, .. }
                if user_code.as_ref() == "ABCD-EFGH" && link.as_ref() == LINK),
            "the code and the link to copy stay on screen"
        );
    });
}

/// "Open the page again" opens it again, and the screen follows the newest answer.
#[gpui_kit::test]
fn opening_again_after_a_failure_shows_the_new_answer(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = waiting(cx, &backend);
    let asked = opener(cx, vec![Err("open ended with exit code 1".into()), Ok(())]);
    code_arrives(&workspace, cx);
    assert_eq!(browser(&workspace, cx), Browser::Failed);
    let view = workspace.read_with(cx, |workspace, _| workspace.sign_in.view.clone());
    view.update(cx, |view, cx| view.open_page(LINK.into(), cx));
    assert_eq!(browser(&workspace, cx), Browser::Opening, "the old answer goes at once");
    cx.run_until_parked();
    assert_eq!(browser(&workspace, cx), Browser::Opened);
    assert_eq!(asked.lock().unwrap().len(), 2);
}

/// A second open before the first answers replaces it: the first one's late failure never shows.
/// The fake answers by link, not by turn: the two opens run in any order the executor picks.
#[gpui_kit::test]
fn a_newer_open_replaces_an_earlier_one(cx: &mut TestAppContext) {
    const EARLIER: &str = "https://ui.test/app/device?code=WXYZ-0000";
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = waiting(cx, &backend);
    cx.update(|_, cx| {
        cx.set_global(Opener(Arc::new(|link: &str| {
            if link.contains("WXYZ-0000") {
                Err("first".into())
            } else {
                Ok(())
            }
        })))
    });
    let view = workspace.read_with(cx, |workspace, _| workspace.sign_in.view.clone());
    view.update(cx, |view, cx| {
        view.open_page(EARLIER.into(), cx);
        view.open_page(LINK.into(), cx);
    });
    cx.run_until_parked();
    assert_eq!(browser(&workspace, cx), Browser::Opened);
}

/// While the code is on its way the page has no link yet, so Cancel is there: a slow Nexus never holds the person.
#[gpui_kit::test]
fn the_browser_sign_in_can_stop_before_its_code_arrives(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = waiting(cx, &backend);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let cancel = cx
        .debug_bounds("sign-in-cancel")
        .expect("Cancel shows while the code is on its way");
    cx.simulate_click(cancel.center(), gpui_kit::Modifiers::none());
    cx.run_until_parked();
    assert!(backend.calls.lock().unwrap().contains(&"cancel_sign_in"));
    workspace.read_with(cx, |workspace, _| {
        assert!(matches!(workspace.auth, Auth::SignedOut { error: None }))
    });
    // Sign in again: a new attempt starts.
    let view = workspace.read_with(cx, |workspace, _| workspace.sign_in.view.clone());
    view.update(cx, |_, cx| cx.emit(SignInEvent::Submit));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| assert!(matches!(workspace.auth, Auth::Checking)));
}

/// Approved in the browser: the window comes back in front of it.
#[gpui_kit::test]
fn the_window_comes_back_when_the_browser_approves(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = waiting(cx, &backend);
    let _asked = opener(cx, vec![Ok(())]);
    code_arrives(&workspace, cx);
    cx.deactivate_window();
    assert!(!cx.update(|window, _| window.is_window_active()));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.handle(Event::SignedIn, window, cx)
    });
    cx.run_until_parked();
    assert!(cx.update(|window, _| window.is_window_active()));
}
