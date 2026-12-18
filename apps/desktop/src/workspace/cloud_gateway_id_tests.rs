//! An earlier cloud session of a machine that now runs a later one, opened by Gateway's id (`cs_…`). The machine holds
//! only its latest session, so the earlier one found no machine: nothing held its reads and sends, which went by
//! `cs_…` to this computer's runner ("No session cs_…"). Gateway's row names its machine and its own id (`t_…`).

use gpui_kit::{Entity, TestAppContext, VisualTestContext};

use crate::cloud::CloudState;
use crate::code::cloud_children::tests;
use crate::code::{CodeProject, CodeSession};
use crate::session_key::SessionKey;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::{Auth, View, Workspace};

/// Machine `cm_1` runs session `2` (`t_2`) now. Gateway's row names session `1`, its own id `t_1` and the machine.
/// Session `1` is open by Gateway's id.
fn workspace(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            std::sync::Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace.auth = Auth::SignedIn;
        let mut machine = tests::machine("cm_1", &tests::id(2), CloudState::Sleeping);
        machine.info.thread_id = Some("t_2".into());
        workspace.set_cloud_machines(vec![machine]);
        let row = serde_json::json!({
            "id": tests::id(1), "threadId": "t_1", "state": "running", "depth": 0, "machine": { "id": "cm_1" }
        });
        let row = serde_json::from_value(row).expect("a Gateway session");
        workspace.code_state.gateway_tree.answered(Some(vec![row]));
        let mut view = crate::workspace::code_view::new_code_view(tests::id(1), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace
    });
    cx.run_until_parked();
    (workspace, cx)
}

/// The machine lists both its sessions.
fn listed() -> CodeProject {
    let sessions: Vec<CodeSession> = ["t_1", "t_2"]
        .into_iter()
        .map(|id| {
            let mut session = tests::session(id, "cloud-web", None);
            session.machine = Some("cm_1".into());
            session
        })
        .collect();
    CodeProject {
        id: "cloud-web".into(),
        name: "cloud-web".into(),
        branch: None,
        pinned: false,
        remotes: Vec::new(),
        sessions,
        machine: Some("cm_1".into()),
        added_at: 0,
        empty_workspace: false,
    }
}

#[gpui_kit::test]
fn an_earlier_session_is_held_until_its_machine_routes_its_own_id(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    let earlier = tests::id(1);
    workspace.read_with(cx, |workspace, _| {
        for id in [earlier.as_str(), "t_1"] {
            let machine = workspace
                .cloud_machine_of_session(id)
                .map(|machine| machine.id.as_str());
            assert_eq!(machine, Some("cm_1"), "{id}: found on the machine Gateway's row names");
            let key = workspace.session_key(id);
            assert_eq!(
                key,
                SessionKey::Opening {
                    id: id.to_string(),
                    machine: "cm_1".into(),
                    own: Some("t_1".into()),
                },
                "{id}: its own id from Gateway's row, and nothing is read or sent until the machine routes it"
            );
        }
        assert_eq!(
            workspace.session_key(&tests::id(2)).id(),
            "t_2",
            "the later session keeps its own"
        );
    });

    // The machine woke and lists both: the open view goes on under the earlier session's own id.
    workspace.update(cx, |workspace, cx| {
        workspace.projects = vec![listed()];
        workspace.settle_open_id(cx);
    });
    workspace.read_with(cx, |workspace, _| {
        assert!(matches!(&workspace.view, View::Code(view) if view.id == "t_1"));
        assert!(workspace.session_key("t_1").route().is_some());
    });
}
