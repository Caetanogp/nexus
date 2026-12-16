use super::*;
use nexus_workbench::source_host::Host;

const FIRST: &str = "https://github.com/example/repo/pull/7";
const SECOND: &str = "https://github.com/example/repo/pull/9";
const OTHER_REPO: &str = "https://github.com/example/other/pull/9";

fn pull(url: &str, state: &str, draft: bool) -> PullRequestStatus {
    PullRequestStatus {
        number: number_of(url).expect("number"),
        title: "Fix the thing".into(),
        url: url.into(),
        draft,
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

#[test]
fn a_call_names_urls_and_numbers_once_each() {
    let args = json!({"pull_requests": [FIRST, 9, "#12", "!13", FIRST]});
    assert_eq!(
        named(&args).expect("named"),
        vec![FIRST.to_string(), "9".into(), "12".into(), "13".into()]
    );
    assert!(named(&json!({})).is_err(), "no list");
    assert!(named(&json!({"pull_requests": []})).is_err(), "an empty list");
    assert!(
        named(&json!({"pull_requests": [true]})).is_err(),
        "not a URL or a number"
    );
    assert!(
        named(&json!({"pull_requests": ["https://github.com/example/repo/issues/7"]})).is_err(),
        "an issue is not a pull request"
    );
    let many: Vec<u64> = (1..=MAX_PULLS_PER_CALL as u64 + 1).collect();
    assert!(named(&json!({ "pull_requests": many })).is_err(), "too many");
}

#[test]
fn a_number_detaches_the_one_attached_pull_request_with_it() {
    assert_eq!(resolve_saved("7", &[FIRST, SECOND]), Ok(FIRST.to_string()));
    assert_eq!(
        resolve_saved(SECOND, &[FIRST]),
        Ok(SECOND.to_string()),
        "a URL as given"
    );
    assert!(resolve_saved("8", &[FIRST, SECOND]).is_err(), "none has it");
    let both = resolve_saved("9", &[SECOND, OTHER_REPO]).expect_err("two repositories");
    assert!(both.contains(SECOND) && both.contains(OTHER_REPO), "{both}");
}

#[test]
fn detaching_keeps_it_off_and_ends_the_agents_watch_on_it() {
    let mut entry = AutoWake {
        agent: true,
        target: Some("7".into()),
        ..AutoWake::default()
    };
    detach_in(&mut entry, &[FIRST.to_string()]);
    detach_in(&mut entry, &[FIRST.to_string()]);
    assert_eq!(entry.detached, vec![FIRST.to_string()], "once");
    assert!(!entry.agent && entry.target.is_none(), "it watched #7");

    let mut other = AutoWake {
        agent: true,
        target: Some(SECOND.into()),
        ..AutoWake::default()
    };
    detach_in(&mut other, &[FIRST.to_string()]);
    assert!(
        other.agent && other.target.as_deref() == Some(SECOND),
        "another one's watch goes on"
    );

    reattach(&mut entry, &[FIRST.to_string()]);
    assert!(entry.detached.is_empty());
    assert_eq!(entry, AutoWake::default(), "nothing left: the settings entry goes");
}

#[test]
fn a_detached_pull_request_leaves_what_the_windows_show() {
    let mut state = PullWatch {
        needs_you: true,
        ..PullWatch::default()
    };
    for status in [pull(FIRST, "OPEN", false), pull(SECOND, "OPEN", false)] {
        upsert(&mut state.pulls, &status);
    }
    focus(&mut state);
    drop_from(&mut state, &[SECOND.to_string()]);
    assert_eq!(state.pulls.len(), 1);
    assert_eq!(state.status.as_ref().map(|status| status.url.as_str()), Some(FIRST));
    assert!(state.needs_you, "the one left may still need the person");
    drop_from(&mut state, &[FIRST.to_string()]);
    assert!(state.pulls.is_empty() && state.status.is_none() && !state.needs_you);
}

#[test]
fn the_list_says_what_is_attached_found_and_detached() {
    let known = [
        pull(FIRST, "OPEN", true),
        pull(SECOND, "MERGED", false),
        pull(OTHER_REPO, "OPEN", false),
    ];
    let detached = ["https://github.com/example/repo/pull/3".to_string()];
    let text = list_text(
        &[FIRST, SECOND, "https://github.com/example/repo/pull/11"],
        &known,
        &detached,
        None,
    );
    assert!(
        text.contains(&format!("- #7 \u{201c}Fix the thing\u{201d} (draft) {FIRST}")),
        "{text}"
    );
    assert!(text.contains(&format!("(merged) {SECOND}")), "{text}");
    assert!(text.contains("pull/11 (not read yet)"), "{text}");
    assert!(
        text.contains(&format!(
            "shown too:\n- #9 \u{201c}Fix the thing\u{201d} (open) {OTHER_REPO}"
        )),
        "{text}"
    );
    assert!(text.ends_with("Detached (attach one again to undo):\n- https://github.com/example/repo/pull/3"));

    assert_eq!(
        list_text(&[], &[], &[], None),
        "No pull requests are attached to this session."
    );
    assert!(list_text(&[], &[], &[], Some(FIRST)).starts_with("This session reviews"));
}

#[test]
fn a_detached_branch_pull_request_reads_as_none_and_is_not_saved_again() {
    use super::super::{DETACHED, Watch, without_detached};
    let detached = [FIRST.to_string()];
    let read = without_detached(Ok(pull(FIRST, "OPEN", false)), &detached);
    assert_eq!(read, Err(DETACHED.to_string()));
    let kept = without_detached(Ok(pull(SECOND, "OPEN", false)), &detached);
    assert_eq!(kept.map(|status| status.url), Ok(SECOND.to_string()));

    // Read as none: no problem shown, nothing to watch on the branch.
    let mut state = PullWatch::default();
    let step = Watch::default().apply(&mut state, read, 1);
    assert_eq!(step.next, None);
    assert!(state.status.is_none() && state.problem.is_none());
}

#[test]
fn only_its_own_tools_come_here() {
    assert!(handles("list_pull_requests") && handles("attach_pull_requests") && handles("detach_pull_requests"));
    assert!(!handles("watch_pull_request") && !handles("request_secret"));
}
