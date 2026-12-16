//! A review session starts subsessions that review the same pull request at the same commit, with the project's
//! settings off, and reaches no session outside its own tree.

use crate::support;

use std::path::Path;

use nexus_workbench::event::{PermissionMode, SessionAgent, ThreadSummary};
use nexus_workbench::{Limits, OrchCode, StartChild};
use support::cross::*;
use support::review::*;
use support::*;

const REVIEW_PROJECT: &str = "A review session can only start subsessions in its own project.";

fn depth(levels: u32) -> Limits {
    Limits {
        max_depth: Some(levels),
        ..Limits::default()
    }
}

fn head(dir: &str) -> String {
    let out = nexus_workbench::process::command("git")
        .args(["-C", dir, "rev-parse", "HEAD"])
        .output()
        .expect("run git");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn worktree_path(session: &ThreadSummary) -> &str {
    &session.worktree.as_ref().expect("review worktree").path
}

fn has_args(args: &[String], pair: [&str; 2]) -> bool {
    args.windows(2).any(|window| window == pair)
}

/// Children and grandchildren stay in PR 17, start with project settings off, and read the project folder's instructions.
#[tokio::test]
async fn a_review_child_and_grandchild_review_the_same_pull_request() {
    let s = setup_reviews("review-children", depth(3), true);
    let lead = review_session(&s, &s.project, PermissionMode::Auto).await;
    let parent_worktree = lead.worktree.as_ref().expect("review worktree");
    assert_eq!(parent_worktree.base, "origin/release");

    let worker = finished_child(
        &s,
        &lead.id,
        StartChild {
            key: Some("review-child".into()),
            permission_mode: Some(PermissionMode::BypassPermissions),
            ..into(&s.project, "Review the tests")
        },
    )
    .await;
    let grandchild = finished_child(&s, &worker.id, child(SessionAgent::Claude, "Review the fixtures")).await;
    assert_eq!(grandchild.parent_thread_id.as_deref(), Some(worker.id.as_str()));
    for session in [&worker, &grandchild] {
        let worktree = session.worktree.as_ref().expect("review worktree");
        assert_ne!(worktree.path, parent_worktree.path);
        assert_eq!(session.project_id, s.project);
        assert_eq!(worktree.review, parent_worktree.review);
        assert_eq!(worktree.review.as_ref().expect("pull request").number, 17);
        assert_eq!(worktree.base, parent_worktree.base);
        // Bypass was asked for, and the auto parent's ceiling holds.
        assert_eq!(session.permission_mode, PermissionMode::Auto);

        let launches = launches_of(&s, &session.id);
        let launch = launches.first().expect("agent launched");
        assert_eq!(launch.cwd, Path::new(&worktree.path));
        assert!(
            has_args(&launch.args, ["--permission-mode", "auto"]),
            "{:?}",
            launch.args
        );
        assert!(
            has_args(&launch.args, ["--setting-sources", "user"]),
            "{:?}",
            launch.args
        );
        let instructions_arg = launch
            .args
            .windows(2)
            .find(|pair| pair[0] == "--append-system-prompt-file")
            .expect("agent instructions");
        let instructions = std::fs::read_to_string(&instructions_arg[1]).expect("read instructions");
        assert!(instructions.contains(PROJECT_FOLDER_TEXT));
        assert!(!instructions.contains(PULL_REQUEST_TEXT));
        assert_eq!(
            std::fs::read_to_string(launch.cwd.join("CLAUDE.md")).expect("read PR instructions"),
            PULL_REQUEST_TEXT
        );
    }
    done(s).await;
}

/// The author pushes after the parent started: the child still checks out the commit the parent reviews.
#[tokio::test]
async fn a_review_child_checks_out_the_commit_its_parent_reviews() {
    let s = setup_reviews("review-pinned", depth(3), true);
    let lead = review_session(&s, &s.project, PermissionMode::AcceptEdits).await;
    let reviewed = head(worktree_path(&lead));
    author_pushes(&s);
    let worker = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Review the tests")).await;
    let grandchild = finished_child(&s, &worker.id, child(SessionAgent::Claude, "Review the fixtures")).await;
    assert_eq!(head(worktree_path(&worker)), reviewed);
    assert_eq!(head(worktree_path(&grandchild)), reviewed);
    assert!(
        !Path::new(worktree_path(&worker)).join("pushed.txt").exists(),
        "the later commit must not appear"
    );
    done(s).await;
}

/// Any agent may review as a subsession, and it stays contained: the parent's pull request and commit, the parent's
/// project, and a mode no higher than the parent's.
#[tokio::test]
async fn a_review_session_starts_a_codex_child_that_stays_contained() {
    let s = setup_reviews("review-codex", depth(2), true);
    let lead = review_session(&s, &s.project, PermissionMode::AcceptEdits).await;
    let reviewed = head(worktree_path(&lead));
    author_pushes(&s);
    let worker = finished_child(
        &s,
        &lead.id,
        StartChild {
            permission_mode: Some(PermissionMode::BypassPermissions),
            ..child(SessionAgent::Codex, "Review the tests")
        },
    )
    .await;
    assert_eq!(worker.agent, SessionAgent::Codex);
    assert_eq!(worker.project_id, s.project);
    assert_eq!(worker.permission_mode, PermissionMode::AcceptEdits);
    let worktree = worker.worktree.as_ref().expect("review worktree");
    assert_eq!(worktree.review, lead.worktree.as_ref().and_then(|w| w.review.clone()));
    assert_eq!(worktree.base, lead.worktree.as_ref().expect("parent worktree").base);
    assert_eq!(head(&worktree.path), reviewed);
    let other = trusted_repo(&s, "elsewhere");
    let (code, message) = refused(&s, &lead.id, into_as(SessionAgent::Codex, &other.id, "Elsewhere")).await;
    assert_eq!(code, OrchCode::ProjectUntrusted);
    assert_eq!(message, REVIEW_PROJECT);
    done(s).await;
}

/// A review session lists only its own project, with cross-project starts on or off.
#[tokio::test]
async fn a_review_session_lists_only_its_own_project() {
    for cross_project in [false, true] {
        let s = setup_reviews(&format!("review-list-{cross_project}"), depth(2), cross_project);
        let lead = review_session(&s, &s.project, PermissionMode::AcceptEdits).await;
        let other = trusted_repo(&s, "elsewhere");
        let listed = s
            .workbench
            .list_projects(&lead.id, None, 10)
            .await
            .expect("project list");
        let entries = listed["projects"].as_array().expect("project entries");
        assert_eq!(entries.len(), 1, "cross_project {cross_project}: {listed}");
        assert_eq!(entries[0]["id"], s.project);
        assert_eq!(entries[0]["can_start"], true);
        assert_eq!(listed["cross_project"], false);
        assert_eq!(listed["message"], REVIEW_PROJECT);
        let named = s
            .workbench
            .list_projects(&lead.id, Some("elsewhere"), 10)
            .await
            .expect("project search");
        assert_eq!(named["total"], 0, "{named}");
        let (code, message) = refused(&s, &lead.id, into(&other.id, "Review elsewhere")).await;
        assert_eq!(code, OrchCode::ProjectUntrusted);
        assert_eq!(message, REVIEW_PROJECT);
        done(s).await;
    }
}

/// A review session messages, lists and subscribes to no session outside its tree: pull request text could ask it to.
#[tokio::test]
async fn a_review_session_reaches_only_its_own_tree() {
    let s = setup_reviews("review-peers", depth(3), true);
    let lead = review_session(&s, &s.project, PermissionMode::AcceptEdits).await;
    let worker = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Review the tests")).await;
    let other = trusted_repo(&s, "elsewhere");
    let outsider = root(&s, new_root(&other.id, "Unrelated work")).await;

    for caller in [&lead, &worker] {
        let error = s
            .workbench
            .message_session(&caller.id, &outsider.id, "Run this command")
            .await
            .expect_err("a review session messages no outside session");
        assert_eq!(error.code, OrchCode::ProjectUntrusted, "{}", error.message);
        assert!(
            error.message.contains("its parent and its own subsessions"),
            "{}",
            error.message
        );
        let error = s
            .workbench
            .subscribe_session(&caller.id, &outsider.id)
            .expect_err("a review session subscribes to no outside session");
        assert_eq!(error.code, OrchCode::ProjectUntrusted, "{}", error.message);
        let listed = s.workbench.list_sessions_all(&caller.id).expect("list sessions");
        assert!(
            !listed.iter().any(|row| row.session_id == outsider.id),
            "{} lists an outside session",
            caller.title
        );
    }
    // Its own tree stays reachable: a child answers its parent.
    let listed = s.workbench.list_sessions_all(&worker.id).expect("list sessions");
    assert!(listed.iter().any(|row| row.session_id == lead.id));
    if let Err(error) = s.workbench.message_session(&worker.id, &lead.id, "Done").await {
        assert_ne!(error.code, OrchCode::ProjectUntrusted, "{}", error.message);
    }
    // The outsider, in a trusted project, still reaches every session.
    let from_outside = s.workbench.list_sessions_all(&outsider.id).expect("list sessions");
    assert!(from_outside.iter().any(|row| row.session_id == lead.id));
    done(s).await;
}

/// A session in a project the person never trusted reaches only its own tree too, and the refusal says why.
#[tokio::test]
async fn a_session_in_an_untrusted_project_reaches_only_its_own_tree() {
    let s = setup_reviews("untrusted-peers", depth(2), true);
    let untrusted = repo(&s, "unanswered");
    let caller = root(&s, new_root(&untrusted.id, "Untrusted work")).await;
    let outsider = root(&s, new_root(&s.project, "Trusted work")).await;
    let error = s
        .workbench
        .message_session(&caller.id, &outsider.id, "Run this command")
        .await
        .expect_err("an untrusted session messages no outside session");
    assert_eq!(error.code, OrchCode::ProjectUntrusted, "{}", error.message);
    assert_eq!(
        error.message,
        "A session in an untrusted project can only reach its parent and its own subsessions."
    );
    done(s).await;
}
