use nexus_client::sessions::{Session, rows as session_rows};
use nexus_workbench::event::SessionAgent;
use nexus_workbench::linked::cloud::CloudChild;

use super::{GatewayTree, READ_EVERY, adopt, nest};
use crate::code::{CodeProject, CodeSession};
use crate::machines::CloudView;

/// A Gateway session id: `cs_` and 40 hex digits.
pub fn id(n: u32) -> String {
    format!("cs_{n:040x}")
}

/// A row of `GET /v1/sessions` to fake: its number, its thread, the session that started it, its machine.
type Row<'a> = (u32, Option<&'a str>, Option<u32>, Option<&'a str>);

/// How deep the session of `n` sits: the parents listed above it in `rows`.
fn depth(rows: &[Row<'_>], n: u32) -> u32 {
    let (mut depth, mut at) = (0, n);
    while let Some(parent) = rows
        .iter()
        .find(|(id, ..)| *id == at)
        .and_then(|(_, _, parent, _)| *parent)
    {
        depth += 1;
        at = parent;
        if depth > rows.len() as u32 {
            break;
        }
    }
    depth
}

/// Gateway's answer to `GET /v1/sessions` for `rows`.
fn gateway_rows(rows: &[Row<'_>]) -> Vec<Session> {
    let sessions: Vec<serde_json::Value> = rows
        .iter()
        .map(|(n, thread, parent, machine)| {
            let machine = (*machine).map(|id| serde_json::json!({ "id": id }));
            let mut row = serde_json::json!({
                "id": id(*n), "threadId": thread, "state": "running", "title": format!("session {n}"),
                "agent": "claude", "machine": machine, "depth": depth(rows, *n),
            });
            if let Some(parent) = parent {
                row["parentSessionId"] = serde_json::json!(id(*parent));
            }
            row
        })
        .collect();
    session_rows(&serde_json::json!({ "sessions": sessions }))
}

pub fn session(id: &str, project: &str, parent: Option<&str>) -> CodeSession {
    CodeSession::of(
        serde_json::from_value(serde_json::json!({
            "id": id, "projectId": project, "title": id, "agent": "claude", "model": null,
            "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [],
            "contextTokens": null, "contextWindow": null, "createdAt": 0, "updatedAt": 1, "archived": false,
            "parentThreadId": parent,
        }))
        .expect("thread"),
    )
}

pub fn project(id: &str, machine: Option<&str>, mut sessions: Vec<CodeSession>) -> CodeProject {
    for session in &mut sessions {
        session.machine = machine.map(str::to_string);
    }
    CodeProject {
        id: id.into(),
        name: id.into(),
        branch: None,
        pinned: false,
        remotes: Vec::new(),
        sessions,
        machine: machine.map(str::to_string),
        added_at: 0,
        empty_workspace: false,
    }
}

pub fn child(id: &str, parent: &str) -> CloudChild {
    CloudChild {
        id: id.into(),
        parent_id: parent.into(),
        key: id.into(),
        title: format!("{id} work"),
        agent: SessionAgent::Codex,
        model: None,
        repo: Some("acme/site".into()),
        depth: 1,
        created_at: 7,
        delivered_seq: 0,
        delivered_end: false,
    }
}

pub fn machine(id: &str, session: &str, state: crate::cloud::CloudState) -> CloudView {
    CloudView {
        id: id.into(),
        info: crate::cloud::CloudInfo {
            provider: "nexus".into(),
            size: "small".into(),
            vcpu: None,
            memory_gb: None,
            state,
            error: None,
            sleeping_since: None,
            session_id: Some(session.into()),
            title: None,
            queued_until: None,
            stop_reason: None,
            repo: None,
            thread_id: None,
        },
        status: nexus_remote::machine::Status::Closed,
        progress: None,
        read: true,
    }
}

fn rows(projects: &[CodeProject]) -> Vec<(String, String, Option<String>, Option<String>)> {
    projects
        .iter()
        .flat_map(|project| &project.sessions)
        .map(|s| (s.id.clone(), s.project_id.clone(), s.parent.clone(), s.machine.clone()))
        .collect()
}

#[test]
fn a_cloud_child_started_on_another_device_nests_under_its_parent_here() {
    let mut projects = vec![project("p", None, vec![session("t_a", "p", None)])];
    let gateway = gateway_rows(&[(1, Some("t_a"), None, None), (2, Some("t_b"), Some(1), Some("cm_1"))]);
    nest(&mut projects, &gateway);
    assert_eq!(projects.len(), 1, "the child joins its parent's project");
    let some = |text: &str| Some(text.to_string());
    assert_eq!(
        rows(&projects),
        [
            ("t_a".into(), "p".into(), None, None),
            ("t_b".into(), "p".into(), some("t_a"), some("cm_1"))
        ]
    );
    assert_eq!(projects[0].sessions[1].title, "session 2", "the row's own title");
}

#[test]
fn a_local_child_of_a_cloud_parent_nests_under_the_parents_thread() {
    let mut projects = vec![
        project("p", None, vec![session("t_c", "p", None)]),
        project("m-p", Some("cm_1"), vec![session("t_b", "m-p", None)]),
    ];
    let gateway = gateway_rows(&[(1, Some("t_b"), None, Some("cm_1")), (2, Some("t_c"), Some(1), None)]);
    nest(&mut projects, &gateway);
    assert_eq!(projects.len(), 2, "a local project left with no session stays");
    let some = |text: &str| Some(text.to_string());
    assert_eq!(
        rows(&projects),
        [
            ("t_b".into(), "m-p".into(), None, some("cm_1")),
            ("t_c".into(), "m-p".into(), some("t_b"), None)
        ]
    );
}

#[test]
fn a_child_whose_parent_this_computer_does_not_list_stays_where_it_is() {
    let mut projects = vec![project("p", None, vec![session("t_c", "p", None)])];
    let gateway = gateway_rows(&[(1, Some("t_c"), Some(9), None)]);
    nest(&mut projects, &gateway);
    assert_eq!(rows(&projects), [("t_c".into(), "p".into(), None, None)]);
}

#[test]
fn an_adopted_stand_in_and_its_read_session_are_one_row() {
    let mut projects = vec![project("p", None, vec![session("lead", "p", None)])];
    let machines = [machine("cm_1", &id(2), crate::cloud::CloudState::Sleeping)];
    adopt(&mut projects, &[child(&id(2), "lead")], &machines);
    let gateway = gateway_rows(&[
        (1, Some("lead"), None, None),
        (2, Some("t_child"), Some(1), Some("cm_1")),
    ]);
    nest(&mut projects, &gateway);
    let some = |text: &str| Some(text.to_string());
    assert_eq!(
        rows(&projects),
        [
            ("lead".into(), "p".into(), None, None),
            (id(2), "p".into(), some("lead"), some("cm_1"))
        ],
        "the stand-in adopt made is the child, not a second row"
    );
}

#[test]
fn a_read_cloud_child_leaves_its_machine_project_for_its_parents_tree() {
    let mut projects = vec![
        project(
            "p",
            None,
            vec![session("lead", "p", None), session("local", "p", Some("lead"))],
        ),
        project(
            "m-p",
            Some("cm_1"),
            vec![
                session("t_cloud", "m-p", None),
                session("t_grand", "m-p", Some("t_cloud")),
            ],
        ),
    ];
    let machines = [machine("cm_1", "cs_1", crate::cloud::CloudState::Ready)];
    adopt(&mut projects, &[child("cs_1", "lead")], &machines);
    assert_eq!(projects.len(), 1, "the emptied machine project goes");
    let some = |text: &str| Some(text.to_string());
    assert_eq!(
        rows(&projects),
        [
            ("lead".into(), "p".into(), None, None),
            ("local".into(), "p".into(), some("lead"), None),
            ("t_cloud".into(), "p".into(), some("lead"), some("cm_1")),
            ("t_grand".into(), "p".into(), some("t_cloud"), some("cm_1")),
        ]
    );
}

#[test]
fn an_unread_cloud_child_stands_in_under_its_parent_with_its_start_title() {
    let mut projects = vec![project("p", None, vec![session("lead", "p", None)])];
    let machines = [machine("cm_1", "cs_1", crate::cloud::CloudState::Sleeping)];
    adopt(
        &mut projects,
        &[child("cs_1", "lead"), child("cs_2", "lead")],
        &machines,
    );
    let sessions = &projects[0].sessions;
    assert_eq!(
        rows(&projects)[1..],
        [
            ("cs_1".into(), "p".into(), Some("lead".into()), Some("cm_1".into())),
            ("cs_2".into(), "p".into(), Some("lead".into()), None),
        ]
    );
    assert_eq!(sessions[1].title, "cs_1 work");
    assert_eq!(sessions[1].agent, SessionAgent::Codex);
}

#[test]
fn a_child_whose_parent_is_not_listed_stays_where_it_is() {
    let mut projects = vec![project("m-p", Some("cm_1"), vec![session("t_cloud", "m-p", None)])];
    let machines = [machine("cm_1", "cs_1", crate::cloud::CloudState::Ready)];
    adopt(&mut projects, &[child("cs_1", "gone")], &machines);
    assert_eq!(
        rows(&projects),
        [("t_cloud".into(), "m-p".into(), None, Some("cm_1".into()))]
    );
}

/// The sidebar reads Gateway's sessions once per READ_EVERY, and a read that did not answer keeps the rows it has.
/// A tree belongs to one organization: another scope's rows never file into it.
#[test]
fn another_scope_drops_the_rows_it_read_and_reads_again_at_once() {
    let mut tree = GatewayTree::default();
    let now = std::time::Instant::now();
    tree.for_scope("gw|o1");
    assert!(tree.due(now));
    tree.answered(Some(gateway_rows(&[(1, Some("t_a"), None, None)])));
    tree.for_scope("gw|o1");
    assert_eq!(tree.rows.len(), 1, "the same scope keeps the rows it has");
    assert!(!tree.due(now), "and its read window");
    tree.for_scope("gw|o2");
    assert!(tree.rows.is_empty(), "another organization's rows go");
    assert!(tree.due(now), "and a read is due at once");
}

/// `GET /v1/sessions` lists the newest first, so a grandchild comes before its parent: it must still follow it.
#[test]
fn a_grandchild_moves_with_its_parent_when_gateway_lists_the_newest_first() {
    let mut projects = vec![
        project("p", None, vec![session("t_a", "p", None)]),
        project(
            "m-1",
            Some("cm_1"),
            vec![session("t_b", "m-1", None), session("t_c", "m-1", Some("t_b"))],
        ),
    ];
    let gateway = gateway_rows(&[
        (3, Some("t_c"), Some(2), Some("cm_1")),
        (2, Some("t_b"), Some(1), Some("cm_1")),
        (1, Some("t_a"), None, None),
    ]);
    nest(&mut projects, &gateway);
    let some = |text: &str| Some(text.to_string());
    assert_eq!(
        projects.len(),
        1,
        "the machine project goes once both of its rows moved"
    );
    assert_eq!(
        rows(&projects),
        [
            ("t_a".into(), "p".into(), None, None),
            ("t_b".into(), "p".into(), some("t_a"), some("cm_1")),
            ("t_c".into(), "p".into(), some("t_b"), some("cm_1")),
        ]
    );
}

/// The workbench links a local session's child itself: that link outranks the tree Gateway describes.
#[test]
fn a_link_the_workbench_wrote_keeps_the_parent_a_listed_thread_names() {
    let mut projects = vec![project(
        "p",
        None,
        vec![
            session("t_a", "p", None),
            session("t_c", "p", None),
            session("t_b", "p", Some("t_c")),
        ],
    )];
    let gateway = gateway_rows(&[
        (3, Some("t_b"), Some(1), None),
        (2, Some("t_c"), None, None),
        (1, Some("t_a"), None, None),
    ]);
    nest(&mut projects, &gateway);
    let parent = |id: &str| {
        projects
            .iter()
            .flat_map(|project| &project.sessions)
            .find(|session| session.id == id)
            .and_then(|session| session.parent.clone())
    };
    assert_eq!(
        parent("t_b").as_deref(),
        Some("t_c"),
        "the stored parent wins over the one Gateway's order names"
    );
}
#[test]
fn the_gateway_tree_reads_at_most_once_per_interval_and_keeps_rows_on_a_failed_read() {
    let mut tree = GatewayTree::default();
    let start = std::time::Instant::now();
    assert!(tree.due(start));
    assert!(!tree.due(start + READ_EVERY / 2));
    assert!(tree.due(start + READ_EVERY));
    let rows = gateway_rows(&[(1, Some("t_a"), None, None), (2, Some("t_b"), Some(1), None)]);
    tree.answered(Some(rows.clone()));
    tree.answered(None);
    assert_eq!(tree.rows, rows);
}

/// A list read between two tree reads gets the tree Gateway last answered, so a refresh never flattens it.
#[test]
fn a_new_list_between_two_reads_nests_with_the_rows_kept() {
    let fresh = || {
        vec![
            project("p", None, vec![session("t_a", "p", None)]),
            project("m-1", Some("cm_1"), vec![session("t_b", "m-1", None)]),
        ]
    };
    let mut tree = GatewayTree::default();
    tree.answered(Some(gateway_rows(&[
        (2, Some("t_b"), Some(1), Some("cm_1")),
        (1, Some("t_a"), None, None),
    ])));
    tree.answered(None);
    let mut projects = fresh();
    tree.nest(&mut projects);
    assert_eq!(projects.len(), 1, "the child joins its parent's project");
    assert_eq!(projects[0].sessions[1].parent.as_deref(), Some("t_a"));
}

/// Gateway's `depth` may be absent: the chain of parents orders the links, so a grandchild still moves with its parent.
#[test]
fn a_grandchild_moves_with_its_parent_when_gateway_sends_no_depth() {
    let mut projects = vec![
        project("p", None, vec![session("t_a", "p", None)]),
        project(
            "m-1",
            Some("cm_1"),
            vec![session("t_b", "m-1", None), session("t_c", "m-1", Some("t_b"))],
        ),
    ];
    let mut gateway = gateway_rows(&[
        (3, Some("t_c"), Some(2), Some("cm_1")),
        (2, Some("t_b"), Some(1), Some("cm_1")),
        (1, Some("t_a"), None, None),
    ]);
    for row in &mut gateway {
        row.depth = None;
    }
    nest(&mut projects, &gateway);
    assert_eq!(
        projects.len(),
        1,
        "the machine project goes once both of its rows moved"
    );
    assert_eq!(projects[0].sessions.len(), 3);
}

/// A child that runs on another computer has no cloud machine: it gets no row here, which would read as this computer's.
#[test]
fn a_child_on_another_computer_gets_no_row_here() {
    let mut projects = vec![project("p", None, vec![session("t_a", "p", None)])];
    let gateway = gateway_rows(&[(2, Some("t_b"), Some(1), None), (1, Some("t_a"), None, None)]);
    nest(&mut projects, &gateway);
    assert_eq!(projects[0].sessions.len(), 1);
}

#[test]
fn a_session_ended_here_is_in_no_later_list() {
    let mut tree = GatewayTree::default();
    tree.ended(["t_1".to_string(), id(1)]);
    // This answer was on its way when the session ended.
    tree.answered(Some(gateway_rows(&[
        (1, Some("t_1"), None, Some("cm_1")),
        (2, Some("t_2"), Some(1), Some("cm_2")),
    ])));
    assert_eq!(
        tree.rows().iter().map(|row| row.id.clone()).collect::<Vec<_>>(),
        [id(2)]
    );

    let mut projects = vec![
        project("cloud", Some("cm_1"), vec![session("t_1", "cloud", None)]),
        project(
            "here",
            None,
            vec![session("t_1", "here", None), session("t_9", "here", None)],
        ),
    ];
    tree.nest(&mut projects);
    assert_eq!(
        projects.len(),
        1,
        "the machine's own project goes with its last session"
    );
    assert_eq!(
        projects[0]
            .sessions
            .iter()
            .map(|one| one.id.as_str())
            .collect::<Vec<_>>(),
        ["t_9"]
    );
}
