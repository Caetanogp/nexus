use std::collections::HashMap;

use nexus_pull_requests::badge::Badge;
use nexus_pull_requests::pull_request::PullRequestStatus;

use super::{Member, rollups};

fn pull(number: u64, state: &str) -> PullRequestStatus {
    PullRequestStatus {
        number,
        title: format!("Change {number}"),
        url: format!("https://github.com/example/repo/pull/{number}"),
        draft: false,
        state: state.into(),
        checks: vec![],
        review_decision: None,
        reviews: vec![],
        mergeable: "MERGEABLE".into(),
        host: nexus_workbench::source_host::Host::GitHub,
        head_branch: format!("branch-{number}"),
        base_branch: "main".into(),
        comments: vec![],
    }
}

fn member<'a>(id: &'a str, parent: Option<&'a str>) -> Member<'a> {
    Member { id, parent, title: id }
}

fn watch(read: &[(&str, Vec<PullRequestStatus>)]) -> impl Fn(&str) -> Vec<PullRequestStatus> + use<> {
    let read: HashMap<String, Vec<PullRequestStatus>> =
        read.iter().map(|(id, pulls)| (id.to_string(), pulls.clone())).collect();
    move |id| read.get(id).cloned().unwrap_or_default()
}

#[test]
fn an_open_subsession_pull_request_keeps_the_merged_parent_open() {
    let pulls = watch(&[("lead", vec![pull(3, "MERGED")]), ("child", vec![pull(4, "OPEN")])]);
    let rolled = rollups([member("lead", None), member("child", Some("lead"))], pulls);
    let lead = &rolled["lead"];
    assert_eq!(lead.aggregate.badge, Badge::Open);
    assert_eq!(lead.aggregate.count().as_deref(), Some("1/2"));
    assert_eq!(lead.children.len(), 1);
    assert_eq!(lead.children[0].title, "child");
    assert!(
        !rolled.contains_key("child"),
        "a session with no subsessions has no roll-up"
    );
}

#[test]
fn a_parent_with_no_pull_request_of_its_own_shows_its_subsessions() {
    let pulls = watch(&[("a", vec![pull(1, "MERGED")]), ("b", vec![pull(2, "MERGED")])]);
    let rolled = rollups(
        [
            member("lead", None),
            member("a", Some("lead")),
            member("b", Some("lead")),
        ],
        pulls,
    );
    let lead = &rolled["lead"];
    assert_eq!(lead.aggregate.badge, Badge::Merged);
    assert_eq!(lead.aggregate.total(), 2);
    let titles: Vec<&str> = lead.children.iter().map(|kid| kid.title.as_str()).collect();
    assert_eq!(titles, ["a", "b"]);
}

#[test]
fn a_pull_request_both_have_counts_once() {
    let shared = pull(5, "OPEN");
    let pulls = watch(&[("lead", vec![shared.clone()]), ("child", vec![shared])]);
    let rolled = rollups([member("lead", None), member("child", Some("lead"))], pulls);
    assert!(rolled.is_empty(), "the subsession adds nothing the parent lacks");
}

#[test]
fn subsessions_without_pull_requests_leave_no_roll_up() {
    let pulls = watch(&[("lead", vec![pull(1, "OPEN")])]);
    let rolled = rollups([member("lead", None), member("child", Some("lead"))], pulls);
    assert!(rolled.is_empty());
}
