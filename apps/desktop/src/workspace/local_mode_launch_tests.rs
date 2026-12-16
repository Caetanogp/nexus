//! Launch in Local mode while another process holds the session store's SQLite write lock: the window draws at
//! once, read-only, and runs the sessions when the store opens.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::{Task, TestAppContext};

use super::Entry;
use crate::owner::Owner;
use crate::workspace::navigation::test_backend::BackendProbe;
use crate::workspace::{Auth, View, Workspace, machine_source::MachineSource};

/// The longest first frame this test accepts. The store's busy timeout is 5 s, and a slow CI machine needs time too.
const FIRST_FRAME: Duration = Duration::from_secs(3);

/// A window in Local mode, remembered at launch, on `backend`, registered with the app's windows.
fn launch_window<'a>(
    backend: &BackendProbe,
    cx: &'a mut TestAppContext,
) -> (gpui_kit::Entity<Workspace>, &'a mut gpui_kit::VisualTestContext) {
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let (_, events) = futures::channel::mpsc::unbounded();
        let (_, arrivals) = futures::channel::mpsc::unbounded();
        let mut workspace = Workspace::with_machine_source(
            Arc::new(backend.clone()),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = Task::ready(());
        // A launch that remembers Local mode: the keychain is still read, and the runner is tried for real.
        workspace.auth = Auth::Restoring;
        workspace.local_mode.isolated = false;
        workspace.local_mode.opt_in = crate::local_providers_opt_in::enabled_for_test();
        workspace.local_mode.remembered = true;
        workspace
    });
    let handle = workspace.update_in(cx, |_, window, _| window.window_handle());
    cx.cx.update(|cx| {
        crate::windows::retention_fixtures::register(Arc::new(backend.clone()), handle, workspace.clone(), false, cx)
    });
    (workspace, cx)
}

/// The store in `data`, made as the runner makes it, with a second connection that holds its write lock.
fn held_store(data: &std::path::Path) -> rusqlite::Connection {
    drop(nexus_workbench::store::Store::open(&data.join(nexus_workbench::reader::STORE_FILE)).expect("the store"));
    let other = rusqlite::Connection::open(data.join(nexus_workbench::reader::STORE_FILE)).expect("a connection");
    other.execute_batch("begin immediate").expect("the write lock");
    other
}

#[gpui_kit::test]
fn a_held_write_lock_does_not_hold_up_the_first_frame_and_the_window_runs_the_sessions_once_it_opens(
    cx: &mut TestAppContext,
) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let data = tempfile::tempdir().expect("a data folder");
    let other = held_store(data.path());
    let backend = BackendProbe::new();
    *backend.marker.lock().unwrap() = None;
    // The runner's start opens the store in `data`, as the app's start opens the data folder's.
    let started = data.path().to_path_buf();
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::windows::test_start(
            move |_, scope, _, _| Ok(crate::code_run::test_runner(started.clone(), scope)),
            cx,
        );
    });
    let (workspace, cx) = launch_window(&backend, cx);

    let launched = Instant::now();
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.enter_local(Entry::Launch, window, cx);
    });
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
    let first_frame = launched.elapsed();
    assert!(
        first_frame < FIRST_FRAME,
        "the first frame waited {first_frame:?} for another process's write lock"
    );

    workspace.update_in(cx, |workspace, window, cx| {
        // Local, read-only, with no sign-in card and no Take over: this build's own store still opens.
        assert!(workspace.is_local());
        assert!(matches!(workspace.view, View::NewCode));
        assert!(workspace.runner.is_none());
        assert_eq!(workspace.owner, Owner::Opening);
        assert!(!workspace.owner.can_take_over());
        assert_eq!(workspace.local_code_blocker(), None);
        // A Send before the store opens is refused, and the text stays in the composer.
        workspace
            .composer
            .text
            .update(cx, |input, cx| input.set_value("Reply with OK.", window, cx));
        workspace.submit(window, cx);
        assert!(matches!(workspace.view, View::NewCode));
        assert_eq!(workspace.composer.text.read(cx).value(), "Reply with OK.");
    });

    // The start opens the store while the other process still holds the lock, and waits for it. The other process
    // lets go a moment later: the start ends, and the window runs the sessions.
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        other.execute_batch("commit").expect("the lock lets go");
    });
    cx.run_until_parked();
    release.join().expect("the other process");
    workspace.update_in(cx, |workspace, _, _| {
        assert!(workspace.runner.is_some(), "the window adopts the runner");
        assert_eq!(workspace.owner, Owner::Here);
        assert_eq!(workspace.local_code_blocker(), None);
    });
}

#[gpui_kit::test]
fn a_start_that_another_app_refuses_leaves_the_window_read_only_with_take_over(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    *backend.marker.lock().unwrap() = None;
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::windows::test_start(|_, _, _, _| Err(crate::owner::Refused::Busy), cx);
    });
    let (workspace, cx) = launch_window(&backend, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.enter_local(Entry::Launch, window, cx);
        assert_eq!(workspace.owner, Owner::Opening);
    });
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, _| {
        assert!(workspace.is_local());
        assert!(workspace.runner.is_none());
        assert_eq!(workspace.owner, Owner::Elsewhere { waited: false });
        assert!(workspace.owner.can_take_over());
    });
}
