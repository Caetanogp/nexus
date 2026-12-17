//! A machine session's Commands in a window of their own: the owner, when it ends, and the return.
use super::super::{follow_links, returning, revoke_stale};
use super::*;

const MACHINE: &str = "m_server";
const REMOTE: &str = "commands-server-session";

#[gpui_kit::test]
fn a_machines_commands_move_return_and_end_with_their_session(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    // The machine's calls answer from its own threads.
    cx.executor().allow_parking();
    let probe = Probe::new();
    let source = SourceStore::new(&probe);
    let (workspace, _, cx) = setup(cx, &probe, &source);
    let now = nexus_workbench::now_ms();
    let summary = serde_json::from_value(json!({
        "id": REMOTE, "projectId": "p_server", "title": "Server commands", "agent": "claude", "model": null,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [],
        "contextTokens": null, "contextWindow": null, "createdAt": now, "updatedAt": now, "archived": false
    }))
    .expect("production ThreadSummary");
    workspace.update_in(cx, |workspace, window, cx| {
        let machines = workspace.machine_source.clone();
        machines.fixture_server_session(MACHINE, summary);
        workspace.fixture_select_files_session(REMOTE, window, cx);
        let (key, runner, guard) = workspace
            .commands_attached_source(REMOTE, window.window_handle().window_id(), cx)
            .expect("the machine's session owns its Commands");
        assert!(key.source == Source::Machine(MACHINE.into()));
        let commands = cx
            .new(|cx| SharedTerminals::new_server(runner, machines, MACHINE.into(), REMOTE.into(), guard, window, cx));
        workspace.fixture_bind_commands(key, commands);
        workspace
            .detach_commands(window, cx)
            .expect("a machine session's Commands move");
    });
    cx.run_until_parked();
    let shown = |cx: &mut VisualTestContext| {
        cx.cx.update(|cx| {
            follow_links(cx);
            let entry = &cx.global::<Registry>().entries[0];
            let Presentation::Detached { window, commands } = &entry.presentation else {
                panic!("a window of its own")
            };
            let away = entry.away.clone().expect("the fixture's server never connects");
            assert!(away.contains("not connected"), "{away}");
            assert!(commands.read(cx).is_current());
            (entry.id, window.window_id())
        })
    };
    let (owner, window) = shown(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        assert!(
            workspace.fixture_local_commands(window, cx).is_none(),
            "the pane shows the window's place, not a second copy"
        );
    });
    cx.cx.update(|cx| returning::return_from(owner, window, false, cx));
    draw(cx);
    let returned = workspace
        .read_with(cx, |workspace, _| workspace.fixture_attached_commands(REMOTE))
        .expect("the pane is back");
    returned.read_with(cx, |commands, _| assert!(commands.is_current()));
    workspace
        .update_in(cx, |workspace, window, cx| workspace.detach_commands(window, cx))
        .expect("they move again");
    cx.run_until_parked();
    shown(cx);
    workspace.read_with(cx, |workspace, _| workspace.machine_source.forget(MACHINE));
    cx.cx.update(revoke_stale);
    cx.run_until_parked();
    assert!(cx.cx.update(|cx| cx.global::<Registry>().entries.is_empty()));
}
