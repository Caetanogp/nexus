use super::*;
use crate::watch::{AutoWake, wakes};
use nexus_workbench::source_host::Host;

fn url(number: u64) -> String {
    format!("https://github.com/example/repo/pull/{number}")
}

fn pull(number: u64, state: &str) -> PullRequestStatus {
    PullRequestStatus {
        number,
        title: "Fix the thing".into(),
        url: url(number),
        draft: false,
        state: state.into(),
        checks: Vec::new(),
        review_decision: None,
        reviews: Vec::new(),
        mergeable: "MERGEABLE".into(),
        host: Host::GitHub,
        head_branch: String::new(),
        base_branch: String::new(),
        comments: Vec::new(),
    }
}

/// The pull requests a session saved, and the watch read.
fn pulls<'a>(saved: &'a [String], read: &'a [PullRequestStatus]) -> Pulls<'a> {
    Pulls {
        saved: saved.iter().map(String::as_str).collect(),
        read,
    }
}

fn merge_news() -> News {
    News {
        ended: Some("MERGED".into()),
        ..News::default()
    }
}

#[test]
fn one_merged_pull_request_does_not_settle_a_session_with_others_open() {
    let saved = [url(1), url(2), url(3)];
    let read = [pull(3, "OPEN"), pull(2, "OPEN"), pull(1, "MERGED")];
    assert_eq!(merged(&pulls(&saved, &read), &[]), None, "1 of 3 merged, 2 open");

    let read = [pull(3, "CLOSED"), pull(2, "MERGED"), pull(1, "MERGED")];
    assert_eq!(
        merged(&pulls(&saved, &read), &[]),
        Some(2),
        "all ended: the newest merge"
    );
}

#[test]
fn a_saved_pull_request_the_watch_has_not_read_may_be_open() {
    let saved = [url(1), url(2)];
    let read = [pull(1, "MERGED")];
    assert_eq!(merged(&pulls(&saved, &read), &[]), None, "#2 not read yet");
    let saved = [format!("{}/", url(1))];
    assert_eq!(
        merged(&pulls(&saved, &read), &[]),
        Some(1),
        "the same link, with a trailing slash"
    );
}

#[test]
fn a_subsessions_open_pull_request_keeps_its_parent() {
    let saved = [url(1)];
    let read = [pull(1, "MERGED")];
    let own = pulls(&saved, &read);
    let child_saved = [url(5)];
    let child_open = [pull(5, "OPEN")];
    assert_eq!(merged(&own, &[pulls(&child_saved, &child_open)]), None, "child PR open");
    assert_eq!(merged(&own, &[pulls(&child_saved, &[])]), None, "child PR not read yet");
    let child_merged = [pull(5, "MERGED")];
    assert_eq!(merged(&own, &[pulls(&child_saved, &child_merged)]), Some(1));
    assert_eq!(
        merged(&pulls(&[], &[]), &[pulls(&child_saved, &child_merged)]),
        None,
        "a child's merge alone does not settle the parent"
    );
}

#[test]
fn an_agent_told_of_the_merge_settles_only_after_its_next_turn_ends() {
    let saved = [url(1)];
    let read = [pull(1, "MERGED")];
    let own = pulls(&saved, &read);
    let armed = AutoWake {
        agent: true,
        ..AutoWake::default()
    };
    let news = merge_news();
    let woke = wakes(&armed, &news);
    assert!(woke, "the agent's own watch tells it of the merge");
    let mut acks = Acks::default();
    if told_merge(&news, woke) {
        acks.told("t_1");
    }
    assert!(acks.waits("t_1"), "AwaitingAck: no settle yet");
    assert!(merged(&own, &[]).is_some(), "the pull requests alone would settle it");
    assert!(acks.turn_ended("t_1"), "its next turn ends: it may settle");
    assert!(!acks.waits("t_1"));
    assert!(!acks.turn_ended("t_1"), "once");
}

#[test]
fn an_agent_not_told_of_the_merge_settles_at_once() {
    let news = merge_news();
    let mut acks = Acks::default();
    for auto in [
        AutoWake::default(),
        AutoWake {
            on: true,
            ..AutoWake::default()
        },
    ] {
        let woke = wakes(&auto, &news);
        if told_merge(&news, woke) {
            acks.told("t_1");
        }
    }
    assert!(!acks.waits("t_1"), "no watch of the agent's own: settle at once");
    assert!(!told_merge(&news, false), "a message that failed told nothing");
    let closed = News {
        ended: Some("CLOSED".into()),
        ..News::default()
    };
    assert!(!told_merge(&closed, true), "a close is not a merge");
}
