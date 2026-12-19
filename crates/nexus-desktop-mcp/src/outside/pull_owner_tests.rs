use serde_json::json;

use super::*;

const PR: &str = "https://github.com/Acme/App/pull/7";

/// A session that holds `pulls` in its project's folder, `created` among them.
fn session(id: &str, updated_at: i64, pulls: &[&str], created: &[&str]) -> ThreadSummary {
    serde_json::from_value(json!({
        "id": id, "projectId": "p", "title": id, "agent": "claude", "model": null,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [],
        "contextTokens": null, "contextWindow": null, "createdAt": 0, "updatedAt": updated_at, "archived": false,
        "pullRequests": pulls, "createdPullRequests": created,
    }))
    .expect("a summary")
}

fn handed_off(mut thread: ThreadSummary, from: &str) -> ThreadSummary {
    thread.handoff_from = serde_json::from_value(json!({"threadId": from, "title": from, "agent": "claude"})).ok();
    thread
}

fn ranked(threads: &[ThreadSummary], text: &str) -> Vec<(String, &'static str)> {
    let key = pull_key(text).expect("a pull request");
    holders(threads, &key)
        .into_iter()
        .map(|(thread, role)| (thread.id, role.as_str()))
        .collect()
}

#[test]
fn a_pull_request_is_named_by_its_link_or_owner_repo_and_number() {
    let key = pull_key(PR);
    assert!(key.is_some());
    assert_eq!(pull_key("acme/app#7"), key);
    assert_eq!(pull_key(" github.com/acme/app/pull/7/files "), key);
    assert_ne!(pull_key("acme/app#8"), key);
    assert_ne!(pull_key("acme/other#7"), key);
    for refused in ["#7", "7", "app#7", "acme/app#0", "acme/app#x", "not a link", ""] {
        assert_eq!(pull_key(refused), None, "{refused}");
    }
}

/// The creator ranks first even when older; an attacher follows; a session holding another pull request is left out.
#[test]
fn the_creator_ranks_before_the_sessions_that_attached_it() {
    let threads = [
        // Its link in another case names the same pull request.
        session("attacher", 9, &["https://github.com/acme/app/pull/7"], &[]),
        session("creator", 1, &[PR], &[PR]),
        session(
            "other",
            5,
            &["https://github.com/acme/app/pull/8"],
            &["https://github.com/acme/app/pull/8"],
        ),
    ];
    assert_eq!(
        ranked(&threads, "acme/app#7"),
        [("creator".into(), "creator"), ("attacher".into(), "attacher")]
    );
}

/// An archived creator's live successor owns the pull request, though an older handoff did not copy the link; the
/// archived creator stays, after the live owner and before the attachers.
#[test]
fn an_archived_creators_live_successor_owns_it() {
    let mut creator = session("old", 9, &[PR], &[PR]);
    creator.archived = true;
    let mut middle = handed_off(session("middle", 8, &[], &[]), "old");
    middle.archived = true;
    let threads = [
        creator,
        middle,
        handed_off(session("new", 1, &[], &[]), "middle"),
        session("attacher", 10, &[PR], &[]),
    ];
    assert_eq!(
        ranked(&threads, PR),
        [
            ("new".into(), "successor"),
            ("old".into(), "creator"),
            ("attacher".into(), "attacher"),
        ]
    );
}

/// An archived creator with no live successor still owns it, ahead of a live attacher.
#[test]
fn an_archived_creator_with_no_successor_ranks_before_attachers() {
    let mut creator = session("old", 1, &[PR], &[PR]);
    creator.archived = true;
    let threads = [session("attacher", 9, &[PR], &[]), creator];
    assert_eq!(
        ranked(&threads, PR),
        [("old".into(), "creator"), ("attacher".into(), "attacher")]
    );
}
