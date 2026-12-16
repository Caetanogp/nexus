//! Subsessions the person starts under a session from the app ("Run in a subsession" on their message,
//! `Workbench::start_person_child`): a proposal that revisits design decision D4, under which only agents start them.
//! The start goes through the agent's admission, nests under its parent, takes the parent's agent, model, effort and
//! mode, gets a worktree of its own, and its result comes back to the parent like an agent's child's. It joins no
//! group, and its first message is the person's own. In a project that is a folder of repositories it works in the
//! repository its parent works in.

use crate::support;

use std::path::{Path, PathBuf};

use nexus_workbench::event::{Effort, PermissionMode, SessionAgent, ThreadStatus, WbEvent};
use nexus_workbench::linked::results::RESULTS_HEADER;
use nexus_workbench::{Limits, NewThread, NewWorktree, OrchCode, ThreadPatch};
use support::*;

#[tokio::test]
async fn a_persons_subsession_nests_under_its_parent_on_the_parents_choices_and_reports_back() {
    let s = setup("person-start", bounded());
    // The lead's turn is under way: an agent's start in it would join its group.
    let lead = root_at_work(
        &s,
        NewThread {
            model: Some("claude-lead".into()),
            effort: Some(Effort::High),
            ..new_root(&s.project, "relay Plan the release")
        },
    )
    .await;
    let started = s
        .workbench
        .start_person_child(&lead.id, "Build the changelog")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(started.status, ThreadStatus::Starting);
    assert_eq!(started.parent_thread_id.as_deref(), Some(lead.id.as_str()));
    assert_eq!(started.spawned_by.as_deref(), Some("person"));
    assert_eq!(started.group_id, None, "the person's start is no turn's fan-out");
    assert_eq!(started.depth, 1);
    assert_eq!(started.agent, SessionAgent::Claude);
    assert_eq!(started.model.as_deref(), Some("claude-lead"));
    assert_eq!(started.effort, Some(Effort::High));
    assert_eq!(started.permission_mode, PermissionMode::AcceptEdits);

    let events = wait_for(&s.workbench, &started.id, |e| turn_ends(e).len() == 1).await;
    // Its first message is the person's, not one from the parent.
    assert_eq!(users(&events), [("Build the changelog".to_string(), None)]);
    let done = thread(&s.workbench, &started.id);
    let worktree = done.worktree.unwrap_or_else(|| panic!("a worktree"));
    assert_eq!(worktree.base, "main");
    let launch = launches_of(&s, &started.id).pop().unwrap_or_else(|| panic!("a launch"));
    assert_eq!(launch.cwd, PathBuf::from(&worktree.path));
    assert_eq!(launch.model.as_deref(), Some("claude-lead"));

    // Its result is owed to the parent, as an agent's child's is, and reaches it once its turn ends.
    until("the result is the lead's", || {
        has_result(&s.workbench, &lead.id, &started.id)
    })
    .await;
    end_relay(&s, &lead.id).await;
    wait_for(&s.workbench, &lead.id, |e| {
        e.iter().any(|e| {
            matches!(&e.event, WbEvent::User { text, from: Some(_), .. }
                if text.starts_with(RESULTS_HEADER) && text.contains(&started.id))
        })
    })
    .await;
    support::cross::done(s).await;
}

#[tokio::test]
async fn a_persons_subsession_meets_the_same_limits_as_an_agents() {
    let s = setup(
        "person-limits",
        Limits {
            max_starts: Some(1),
            ..bounded()
        },
    );
    let lead = root(&s, new_root(&s.project, "Plan the release")).await;
    let first = s
        .workbench
        .start_person_child(&lead.id, "Build the changelog")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    wait_for(&s.workbench, &first.id, |e| turn_ends(e).len() == 1).await;
    // The tree's starts count both starters.
    assert_eq!(
        code(s.workbench.start_person_child(&lead.id, "Again").await),
        OrchCode::StartsLimit
    );
    assert_eq!(
        code(
            s.workbench
                .start_child(&lead.id, child(SessionAgent::Claude, "Again"))
                .await
        ),
        OrchCode::StartsLimit
    );
    // At the depth limit (1 here), the child can't have one.
    assert_eq!(
        code(s.workbench.start_person_child(&first.id, "Deeper").await),
        OrchCode::DepthLimit
    );
    // A bad prompt is refused before any row.
    assert_eq!(
        code(s.workbench.start_person_child(&lead.id, "  ").await),
        OrchCode::BadInput
    );
    support::cross::done(s).await;
}

#[tokio::test]
async fn a_session_in_plan_only_or_with_subsessions_off_starts_none_for_the_person_either() {
    let s = setup("person-refused", bounded());
    let lead = root(&s, new_root(&s.project, "Plan the release")).await;
    s.workbench
        .update(&lead.id, mode(PermissionMode::Plan))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        code(s.workbench.start_person_child(&lead.id, "Build it").await),
        OrchCode::PlanMode
    );
    s.workbench
        .update(
            &lead.id,
            ThreadPatch {
                permission_mode: Some(PermissionMode::AcceptEdits),
                orchestration: Some(false),
                ..ThreadPatch::default()
            },
        )
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        code(s.workbench.start_person_child(&lead.id, "Build it").await),
        OrchCode::Off
    );
    assert!(
        s.workbench
            .threads()
            .unwrap_or_default()
            .iter()
            .all(|thread| thread.parent_thread_id.is_none()),
        "no row for a refused start"
    );
    support::cross::done(s).await;
}

/// A workbench over a project folder that is no repository, holding the repositories `api` and `web` (one commit on
/// `main` each).
fn folder_of_repositories(name: &str) -> Setup {
    let s = setup_with(name, Limits::default(), false, |config| config);
    for repo in ["api", "web"] {
        let path = s.root.join("repo").join(repo);
        std::fs::create_dir_all(&path).unwrap_or_else(|e| panic!("{e}"));
        git(&path, &["init", "--quiet", "--initial-branch", "main"]);
        git(&path, &["commit", "--quiet", "--allow-empty", "-m", "one"]);
    }
    s
}

/// The repository whose worktree `dir` is: the folder holding its common `.git`.
fn repository_of(dir: &Path) -> PathBuf {
    let out = nexus_workbench::process::command("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .output()
        .unwrap_or_else(|e| panic!("{e}"));
    let common = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    let repo = common.parent().map(Path::to_path_buf).unwrap_or(common);
    repo.canonicalize().unwrap_or(repo)
}

/// In a project that is a folder of repositories, the person names none: the child works in the repository its
/// parent's worktree was made from.
#[tokio::test]
async fn a_persons_subsession_works_in_the_repository_its_parent_works_in() {
    let s = folder_of_repositories("person-multi");
    let mut new = new_root(&s.project, "Plan the release");
    new.worktree = Some(NewWorktree {
        repo: Some("web".into()),
        ..NewWorktree::default()
    });
    let lead = root(&s, new).await;
    let started = s
        .workbench
        .start_person_child(&lead.id, "Fix the page")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    wait_for(&s.workbench, &started.id, |e| turn_ends(e).len() == 1).await;
    let done = thread(&s.workbench, &started.id);
    let path = PathBuf::from(done.worktree.unwrap_or_else(|| panic!("a worktree")).path);
    assert_eq!(path.parent(), Some(s.root.join("worktrees").join("web").as_path()));
    let web = s.root.join("repo").join("web");
    assert_eq!(repository_of(&path), web.canonicalize().unwrap_or(web));
    let launch = launches_of(&s, &started.id).pop().unwrap_or_else(|| panic!("a launch"));
    assert_eq!(launch.cwd, path);
    support::cross::done(s).await;
}

/// With no worktree to tell by and several repositories, the person's start is refused with the names, before any
/// row, rather than starting a child that fails at once.
#[tokio::test]
async fn a_persons_subsession_with_no_repository_to_tell_by_is_refused_with_the_names() {
    let s = folder_of_repositories("person-multi-refused");
    let lead = root(&s, new_root(&s.project, "Plan the release")).await;
    let before = s.workbench.threads().unwrap_or_default().len();
    let refusal = match s.workbench.start_person_child(&lead.id, "Fix it").await {
        Ok(started) => panic!("started {}", started.id),
        Err(refusal) => refusal,
    };
    assert_eq!(refusal.code, OrchCode::BadInput);
    assert!(
        refusal.message.contains("holds several repositories") && refusal.message.contains("api, web"),
        "{}",
        refusal.message
    );
    assert_eq!(s.workbench.threads().unwrap_or_default().len(), before);
    assert!(worktrees_in(&s.root.join("worktrees")).is_empty());
    support::cross::done(s).await;
}
