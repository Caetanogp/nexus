//! A machine session's Files in a window of its own: whose files it shows, when it closes, and its return.
use super::super::{Registry, follow_links, returning, revoke_stale};
use super::*;
use gpui_kit::WindowId;
use std::sync::atomic::{AtomicBool, Ordering};

const MACHINE: &str = "m_server";
const REMOTE: &str = "files-server-session";

fn hold(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    let now = nexus_workbench::now_ms();
    let summary = serde_json::from_value(json!({
        "id": REMOTE, "projectId": "p_server", "title": "Server files", "agent": "claude", "model": null,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [],
        "contextTokens": null, "contextWindow": null, "createdAt": now, "updatedAt": now, "archived": false
    }))
    .expect("production ThreadSummary");
    workspace.read_with(cx, |workspace, _| {
        workspace.machine_source.fixture_server_session(MACHINE, summary)
    });
}
fn sync(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| workspace.sync_side(window, cx));
    cx.run_until_parked();
}
/// A window on a server's session, whose Files pane is open, moved to a window of its own.
fn moved<'a>(
    cx: &'a mut TestAppContext,
    probe: &Probe,
    source: &SourceStore,
) -> (Entity<Workspace>, u64, WindowId, &'a mut VisualTestContext) {
    // The machine's calls answer from its own threads.
    cx.executor().allow_parking();
    let (workspace, _, cx) = setup(cx, probe, source, &Rpc::default());
    lifecycle::isolate_navigation(&workspace, cx);
    hold(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| select(workspace, REMOTE, window, cx));
    // The first frame on a session takes its own closed pane; the person then opens Files.
    sync(&workspace, cx);
    workspace.update(cx, |workspace, _| workspace.fixture_open_files_pane());
    sync(&workspace, cx);
    let pane = attached(&workspace, cx).expect("the machine's Files pane");
    workspace
        .update_in(cx, |workspace, window, cx| workspace.detach_files(window, cx))
        .expect("a machine session's Files move");
    cx.run_until_parked();
    pane.read_with(cx, |files, _| assert!(files.is_retired()));
    let (owner, window) = cx.cx.update(|cx| {
        let registry = cx.global::<Registry>();
        assert_eq!(registry.entries.len(), 1);
        let entry = &registry.entries[0];
        assert!(entry.origin.key.source == Source::Machine(MACHINE.into()));
        let Presentation::Detached { window, files } = &entry.presentation else {
            panic!("a window of its own")
        };
        assert!(files.read(cx).is_current());
        assert_eq!(entry.origin.title, "Server files");
        (entry.id, window.window_id())
    });
    (workspace, owner, window, cx)
}
#[gpui_kit::test]
fn a_machines_files_move_to_a_window_and_return(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let source = SourceStore::new(&probe);
    let (workspace, owner, window, cx) = moved(cx, &probe, &source);
    sync(&workspace, cx);
    assert!(
        attached(&workspace, cx).is_none(),
        "the pane shows the window's place, not a second copy"
    );
    cx.cx.update(|cx| returning::return_from(owner, window, false, cx));
    cx.run_until_parked();
    lifecycle_draw(cx);
    sync(&workspace, cx);
    let returned = attached(&workspace, cx).expect("the pane is back");
    returned.read_with(cx, |files, _| assert!(files.is_current()));
    workspace.read_with(cx, |workspace, _| assert!(workspace.returns.files.is_none()));
}
#[gpui_kit::test]
fn a_machines_window_says_it_is_away_and_recovers(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let source = SourceStore::new(&probe);
    let (_, owner, _, cx) = moved(cx, &probe, &source);
    let away = |cx: &mut VisualTestContext| {
        cx.cx.update(|cx| {
            follow_links(cx);
            assert!(
                super::super::current(owner, cx),
                "a machine out of reach keeps its window"
            );
            cx.global::<Registry>().id(owner).expect("the owner").away.clone()
        })
    };
    let said = away(cx).expect("the fixture's server never connects");
    assert!(said.contains("not connected"), "{said}");
    let connected = Arc::new(AtomicBool::new(true));
    let link = connected.clone();
    cx.cx.update(|cx| {
        cx.global_mut::<Registry>()
            .id_mut(owner)
            .expect("the owner")
            .origin
            .link = Some(Arc::new(move || {
            (!link.load(Ordering::SeqCst)).then(|| "asleep".to_string())
        }));
    });
    assert_eq!(away(cx), None);
    connected.store(false, Ordering::SeqCst);
    assert_eq!(away(cx).as_deref(), Some("asleep"));
    connected.store(true, Ordering::SeqCst);
    assert_eq!(away(cx), None);
}
fn closes(signed_out: bool, cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let source = SourceStore::new(&probe);
    let (workspace, owner, _, cx) = moved(cx, &probe, &source);
    let guard = cx
        .cx
        .update(|cx| super::super::guard(owner, cx).expect("the window's proof"));
    assert!(guard());
    if signed_out {
        probe.epoch.fetch_add(2, Ordering::SeqCst);
    } else {
        workspace.read_with(cx, |workspace, _| workspace.machine_source.forget(MACHINE));
    }
    cx.cx.update(revoke_stale);
    cx.run_until_parked();
    assert!(cx.cx.update(|cx| cx.global::<Registry>().entries.is_empty()));
    hold(&workspace, cx);
    assert!(!guard(), "the same session on a machine added again is a new source");
}
#[gpui_kit::test]
fn a_removed_session_closes_a_machines_window(cx: &mut TestAppContext) {
    closes(false, cx);
}
#[gpui_kit::test]
fn another_sign_in_closes_a_machines_window(cx: &mut TestAppContext) {
    closes(true, cx);
}
#[gpui_kit::test]
fn the_same_session_id_on_another_machine_is_another_resource(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let source = SourceStore::new(&probe);
    let (workspace, _, _, cx) = moved(cx, &probe, &source);
    workspace.read_with(cx, |workspace, cx| {
        let key = workspace.files_key(REMOTE, cx).expect("the machine's key");
        let mut other = key.clone();
        other.source = Source::Machine("m_other".into());
        assert!(!workspace.files_matches_key(&other, cx));
        assert!(!workspace.files_return_target(&other, cx));
        assert!(workspace.files_matches_key(&key, cx));
    });
}
fn lifecycle_draw(cx: &mut VisualTestContext) {
    source_ingress::draw(cx);
}
