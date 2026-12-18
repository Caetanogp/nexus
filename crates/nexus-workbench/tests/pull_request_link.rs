//! The pull requests the agent opened are saved on its session: the watch found the branch's pull
//! request, and the session keeps its link as if the app's form had opened it. One session may open several, from more
//! than one branch: each is saved once, the latest last. The watch's guess from the branch saves none for a session in
//! its project's folder; the one its agent's `gh pr create` printed is saved there too.

use crate::support;

use nexus_workbench::NewWorktree;
use support::*;

const FIRST: &str = "https://github.com/example/repo/pull/42";
const SECOND: &str = "https://github.com/example/repo/pull/43";

fn pulls(summary: &nexus_workbench::event::ThreadSummary) -> (Vec<String>, Option<String>) {
    let worktree = summary.worktree.as_ref();
    (
        worktree
            .map(|w| w.pulls().into_iter().map(String::from).collect())
            .unwrap_or_default(),
        worktree.and_then(|w| w.pull_request.clone()),
    )
}

#[tokio::test]
async fn a_session_saves_each_pull_request_it_opened_once() {
    let s = setup("pull-request-link", bounded());
    let own = root(
        &s,
        nexus_workbench::NewThread {
            worktree: Some(NewWorktree::default()),
            ..new_root(&s.project, "In a worktree")
        },
    )
    .await;
    let shared = root(&s, new_root(&s.project, "In the folder")).await;

    let linked = s
        .workbench
        .link_pull_request(&own.id, FIRST)
        .unwrap_or_else(|e| panic!("{e}"))
        .unwrap_or_else(|| panic!("a worktree saves its first pull request"));
    assert_eq!(pulls(&linked), (vec![FIRST.to_string()], Some(FIRST.to_string())));
    assert_eq!(linked.updated_at, own.updated_at, "saving a link is not activity");

    let again = s
        .workbench
        .link_pull_request(&own.id, FIRST)
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(again.is_none(), "a saved pull request is saved once");

    let second = s
        .workbench
        .link_pull_request(&own.id, SECOND)
        .unwrap_or_else(|e| panic!("{e}"))
        .unwrap_or_else(|| panic!("a second pull request, from another branch, is saved too"));
    assert_eq!(
        pulls(&second),
        (vec![FIRST.to_string(), SECOND.to_string()], Some(SECOND.to_string())),
        "both kept, oldest first; the latest is the session's pull request"
    );
    assert_eq!(
        pulls(&thread(&s.workbench, &own.id)),
        pulls(&second),
        "saved in the store"
    );

    let folder = s
        .workbench
        .link_pull_request(&shared.id, FIRST)
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(
        folder.is_none(),
        "a session in its project's folder has no branch of its own"
    );
    assert!(thread(&s.workbench, &shared.id).worktree.is_none());

    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// The pull request a session's agent opened from its shell is saved wherever the session works: its `gh pr create`
/// printed it, so no branch is guessed. A session in its project's folder keeps it on the session.
#[tokio::test]
async fn a_pull_request_the_agent_opened_is_saved_in_a_worktree_and_in_the_folder() {
    let s = setup("pull-request-created", bounded());
    let own = root(
        &s,
        nexus_workbench::NewThread {
            worktree: Some(NewWorktree::default()),
            ..new_root(&s.project, "In a worktree")
        },
    )
    .await;
    let shared = root(&s, new_root(&s.project, "In the folder")).await;

    let linked = s
        .workbench
        .link_created_pull_request(&shared.id, FIRST)
        .unwrap_or_else(|e| panic!("{e}"))
        .unwrap_or_else(|| panic!("a session in its project's folder saves the one its agent opened"));
    assert_eq!(linked.pulls(), vec![FIRST]);
    assert_eq!(linked.latest_pull(), Some(FIRST));
    assert_eq!(linked.updated_at, shared.updated_at, "saving a link is not activity");
    let stored = thread(&s.workbench, &shared.id);
    assert!(stored.worktree.is_none());
    assert_eq!(stored.pulls(), vec![FIRST], "saved in the store");
    assert!(
        s.workbench
            .link_created_pull_request(&shared.id, FIRST)
            .unwrap_or_else(|e| panic!("{e}"))
            .is_none(),
        "saved once"
    );
    s.workbench
        .link_created_pull_request(&shared.id, SECOND)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        thread(&s.workbench, &shared.id).latest_pull(),
        Some(SECOND),
        "the latest last"
    );

    s.workbench
        .link_created_pull_request(&own.id, FIRST)
        .unwrap_or_else(|e| panic!("{e}"))
        .unwrap_or_else(|| panic!("a worktree saves it too"));
    assert_eq!(
        pulls(&thread(&s.workbench, &own.id)),
        (vec![FIRST.to_string()], Some(FIRST.to_string()))
    );

    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// Only the agent's `gh pr create` marks a pull request as one the session created: the watch's find on the branch,
/// an attach and a pull request the agent merged or reviewed do not. A create the watch saw first still marks it.
#[tokio::test]
async fn only_a_create_marks_a_pull_request_as_the_sessions_own() {
    const THIRD: &str = "https://github.com/example/repo/pull/44";
    let s = setup("pull-request-created-mark", bounded());
    let own = root(
        &s,
        nexus_workbench::NewThread {
            worktree: Some(NewWorktree::default()),
            ..new_root(&s.project, "In a worktree")
        },
    )
    .await;
    let wb = &s.workbench;
    wb.link_pull_request(&own.id, FIRST).unwrap_or_else(|e| panic!("{e}"));
    wb.attach_pull_requests(&own.id, &[SECOND.to_string()])
        .unwrap_or_else(|e| panic!("{e}"));
    let worked = nexus_workbench::created_pulls::WorkedPull::Url(THIRD.to_string());
    wb.link_worked_pull_request(&own.id, &worked)
        .unwrap_or_else(|e| panic!("{e}"));
    let held = thread(wb, &own.id);
    assert_eq!(held.pulls(), [FIRST, SECOND, THIRD]);
    assert!(held.created_pulls().is_empty(), "{:?}", held.created_pulls());

    let marked = wb
        .link_created_pull_request(&own.id, FIRST)
        .unwrap_or_else(|e| panic!("{e}"))
        .unwrap_or_else(|| panic!("the create marks the one the watch found first"));
    assert_eq!(marked.created_pulls(), [FIRST]);
    assert_eq!(marked.pulls(), [FIRST, SECOND, THIRD], "its place in the list stays");
    assert_eq!(thread(wb, &own.id).created_pulls(), [FIRST], "saved in the store");
    assert!(
        wb.link_created_pull_request(&own.id, FIRST)
            .unwrap_or_else(|e| panic!("{e}"))
            .is_none(),
        "marked once"
    );
    // Taking it off takes the mark too.
    wb.detach_pull_requests(&own.id, &[FIRST.to_string()])
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(thread(wb, &own.id).created_pulls().is_empty());

    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// End to end: the agent's `gh pr create` runs in a session in its project's folder, and the session saves the URL the
/// command printed, during its turn, and tells the windows (`wb:thread`).
#[tokio::test]
async fn a_session_saves_the_pull_request_its_agents_shell_opened() {
    let s = setup("pull-request-shell", bounded());
    let session = root(&s, new_root(&s.project, "openpr")).await;
    let url = "https://github.com/example/repo/pull/77";
    until("the session saves the pull request", || {
        thread(&s.workbench, &session.id).pulls() == vec![url]
    })
    .await;
    assert!(thread(&s.workbench, &session.id).worktree.is_none());
    let told = s
        .host
        .summaries
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .any(|summary| summary.id == session.id && summary.latest_pull() == Some(url));
    assert!(told, "the windows hear of it");

    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// The agent's tools (`attach_pull_requests`, `detach_pull_requests`): a session takes on pull requests another session
/// opened, and lets go of some, in a worktree and in its project's folder.
#[tokio::test]
async fn an_agent_attaches_and_detaches_several_pull_requests() {
    const THIRD: &str = "https://github.com/example/other/pull/7";
    let s = setup("pull-request-attach", bounded());
    let own = root(
        &s,
        nexus_workbench::NewThread {
            worktree: Some(NewWorktree::default()),
            ..new_root(&s.project, "In a worktree")
        },
    )
    .await;
    let shared = root(&s, new_root(&s.project, "In the folder")).await;
    let urls = |list: &[&str]| list.iter().map(|url| url.to_string()).collect::<Vec<_>>();

    let attached = s
        .workbench
        .attach_pull_requests(&own.id, &urls(&[FIRST, SECOND, FIRST]))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(pulls(&attached), (urls(&[FIRST, SECOND]), Some(SECOND.to_string())));
    assert_eq!(attached.updated_at, own.updated_at, "attaching is not activity");
    s.workbench
        .attach_pull_requests(&own.id, &urls(&[THIRD]))
        .unwrap_or_else(|e| panic!("{e}"));

    let detached = s
        .workbench
        .detach_pull_requests(
            &own.id,
            &urls(&[THIRD, SECOND, "https://github.com/example/repo/pull/1"]),
        )
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        pulls(&detached),
        (urls(&[FIRST]), Some(FIRST.to_string())),
        "the latest is the last one left; one it never had changes nothing"
    );
    assert_eq!(
        pulls(&thread(&s.workbench, &own.id)),
        pulls(&detached),
        "saved in the store"
    );

    let folder = s
        .workbench
        .attach_pull_requests(&shared.id, &urls(&[SECOND, FIRST]))
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(folder.worktree.is_none());
    assert_eq!(folder.pulls(), vec![SECOND, FIRST]);
    let folder = s
        .workbench
        .detach_pull_requests(&shared.id, &urls(&[SECOND, FIRST]))
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(folder.pulls().is_empty());
    assert_eq!(folder.latest_pull(), None);

    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// A settled session that gets a new pull request comes back to the list: new work. The merge that settled it still
/// does not settle it again.
#[tokio::test]
async fn a_new_pull_request_brings_a_settled_session_back() {
    let s = setup("pull-request-unsettle", bounded());
    let own = root(
        &s,
        nexus_workbench::NewThread {
            worktree: Some(NewWorktree::default()),
            ..new_root(&s.project, "In a worktree")
        },
    )
    .await;
    let shared = root(&s, new_root(&s.project, "In the folder")).await;
    let settle = |id: &str| {
        s.workbench
            .settle_merged(id, 42)
            .unwrap_or_else(|e| panic!("{e}"))
            .unwrap_or_else(|| panic!("an idle session settles on its merge"))
    };

    settle(&own.id);
    let linked = s
        .workbench
        .link_pull_request(&own.id, SECOND)
        .unwrap_or_else(|e| panic!("{e}"))
        .unwrap_or_else(|| panic!("a new pull request is saved"));
    assert_eq!(linked.aside.settled_at, None, "a new pull request unsettles it");
    assert_eq!(linked.aside.settled_by, Some(42), "the merge that settled it is kept");
    assert_eq!(thread(&s.workbench, &own.id).aside.settled_at, None, "in the store");

    settle(&shared.id);
    let created = s
        .workbench
        .link_created_pull_request(&shared.id, SECOND)
        .unwrap_or_else(|e| panic!("{e}"))
        .unwrap_or_else(|| panic!("the agent's new pull request is saved"));
    assert_eq!(
        created.aside.settled_at, None,
        "the agent's new pull request unsettles it"
    );
    assert_eq!(created.aside.settled_by, Some(42));

    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// An orchestrator is idle while its subsession works: its merge does not settle it then (snooze.rs `free`).
#[tokio::test]
async fn a_merge_does_not_settle_a_session_whose_subsession_works() {
    let s = setup("pull-request-busy-child", bounded());
    let lead = root(&s, new_root(&s.project, "Plan the release")).await;
    let builder = start(
        &s,
        &lead.id,
        nexus_workbench::event::SessionAgent::Claude,
        "Builder",
        "slow Build it",
    )
    .await;
    wait_for(&s.workbench, &builder.id, |e| {
        e.iter()
            .any(|e| matches!(e.event, nexus_workbench::event::WbEvent::TurnStart { .. }))
    })
    .await;
    assert!(!thread(&s.workbench, &lead.id).status.busy(), "the lead is idle");
    assert!(
        s.workbench
            .settle_merged(&lead.id, 7)
            .unwrap_or_else(|e| panic!("{e}"))
            .is_none(),
        "its subsession still works"
    );
    assert_eq!(thread(&s.workbench, &lead.id).aside.settled_at, None);

    s.workbench.stop(&builder.id).unwrap_or_else(|e| panic!("{e}"));
    until_stopped(&s.workbench, &builder.id).await;
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// The agent's plan still has a step to do: a merge does not settle the session (snooze.rs `plan_open`). Once the
/// agent marks every step done, the same merge settles it.
#[tokio::test]
async fn a_merge_does_not_settle_a_session_whose_plan_has_a_step_left() {
    let s = setup("pull-request-open-plan", bounded());
    let lead = root(&s, new_root(&s.project, "Ship the series")).await;
    // A second connection to the same store, as another process writes the log.
    let store =
        nexus_workbench::store::Store::open(&s.root.join("workbench.sqlite3")).unwrap_or_else(|e| panic!("{e}"));
    let write = |second: &str| {
        let todos = serde_json::json!({"todos": [
            {"content": "Open the first pull request", "status": "completed", "activeForm": "Opening it"},
            {"content": "Open the second pull request", "status": second, "activeForm": "Opening it"},
        ]});
        let event = nexus_workbench::event::WbEvent::Tool {
            id: format!("todo-{second}"),
            name: "TodoWrite".into(),
            input: todos,
            parent: None,
        };
        store
            .append(&lead.id, nexus_workbench::now_ms(), &event)
            .unwrap_or_else(|e| panic!("{e}"));
    };
    let settle = || s.workbench.settle_merged(&lead.id, 7).unwrap_or_else(|e| panic!("{e}"));

    write("pending");
    assert!(settle().is_none(), "a step is left to do");
    assert_eq!(thread(&s.workbench, &lead.id).aside.settled_at, None);

    write("completed");
    assert!(settle().is_some(), "every step is done");

    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[test]
fn removing_a_pull_request_leaves_the_last_one_as_the_latest() {
    let mut worktree = nexus_workbench::event::Worktree {
        path: "/w".into(),
        branch: "b".into(),
        base: "origin/main".into(),
        removed: false,
        pull_request: Some(FIRST.into()),
        pull_requests: Vec::new(),
        created_pull_requests: Vec::new(),
        review: None,
        changes: None,
    };
    assert!(!worktree.remove_pull(SECOND), "not its");
    assert_eq!(worktree.pull_request.as_deref(), Some(FIRST));
    assert!(worktree.remove_pull(FIRST), "an older session's one link");
    assert!(worktree.pulls().is_empty() && worktree.pull_request.is_none());

    worktree.add_pull(FIRST);
    worktree.add_pull(SECOND);
    assert!(worktree.remove_pull(SECOND));
    assert_eq!(worktree.pulls(), vec![FIRST]);
    assert_eq!(worktree.pull_request.as_deref(), Some(FIRST));
}

#[test]
fn an_older_sessions_one_link_joins_the_list_first() {
    let mut worktree = nexus_workbench::event::Worktree {
        path: "/w".into(),
        branch: "b".into(),
        base: "origin/main".into(),
        removed: false,
        pull_request: Some(FIRST.into()),
        pull_requests: Vec::new(),
        created_pull_requests: Vec::new(),
        review: None,
        changes: None,
    };
    assert_eq!(worktree.pulls(), vec![FIRST]);
    worktree.add_pull(SECOND);
    assert_eq!(worktree.pulls(), vec![FIRST, SECOND]);
    assert_eq!(worktree.pull_request.as_deref(), Some(SECOND));
    worktree.add_pull(FIRST);
    assert_eq!(worktree.pulls(), vec![FIRST, SECOND], "the list keeps its order");
    assert_eq!(
        worktree.pull_request.as_deref(),
        Some(FIRST),
        "the latest opened again is the session's"
    );
}
