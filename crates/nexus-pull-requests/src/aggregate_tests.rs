use nexus_workbench::source_host::Host;

use super::*;
use crate::pull_request::Check;
use crate::stack;

fn pull(number: u64, state: &str) -> PullRequestStatus {
    PullRequestStatus {
        number,
        title: format!("Pull {number}"),
        url: format!("https://github.com/example/repo/pull/{number}"),
        draft: false,
        state: state.into(),
        checks: vec![],
        review_decision: None,
        reviews: vec![],
        mergeable: "MERGEABLE".into(),
        host: Host::GitHub,
        head_branch: format!("branch-{number}"),
        base_branch: "main".into(),
        comments: vec![],
    }
}

fn failing(mut pull: PullRequestStatus) -> PullRequestStatus {
    pull.checks = vec![Check {
        name: "tests".into(),
        state: "failure".into(),
        url: None,
    }];
    pull
}

#[test]
fn one_merged_and_two_open_reads_open_not_merged() {
    let pulls = [pull(3, "MERGED"), pull(2, "OPEN"), pull(1, "OPEN")];
    let all = Aggregate::of(&pulls).expect("some pull requests");
    assert_eq!(all.badge, Badge::Open);
    assert_eq!(all.lead.state, "OPEN");
    assert_eq!((all.open, all.merged, all.closed), (2, 1, 0));
    assert!(!all.ended());
    assert_eq!(all.count().as_deref(), Some("2/3"));
    assert_eq!(
        all.count_text().as_deref(),
        Some("2 of 3 pull requests open · 1 merged")
    );
}

#[test]
fn all_merged_reads_merged() {
    let pulls = [pull(3, "MERGED"), pull(2, "MERGED")];
    let all = Aggregate::of(&pulls).expect("some pull requests");
    assert_eq!(all.badge, Badge::Merged);
    assert_eq!(all.lead.number, 3, "the newest merged");
    assert!(all.ended());
    assert_eq!(all.count().as_deref(), Some("2"));
}

#[test]
fn closed_and_merged_reads_merged_whichever_is_newest() {
    let pulls = [pull(4, "CLOSED"), pull(3, "MERGED"), pull(1, "CLOSED")];
    let all = Aggregate::of(&pulls).expect("some pull requests");
    assert_eq!(all.badge, Badge::Merged);
    assert_eq!(all.lead.number, 3);
    assert_eq!(
        all.count_text().as_deref(),
        Some("3 pull requests · 1 merged · 2 closed")
    );
}

#[test]
fn closed_only_when_every_one_closed() {
    let all = Aggregate::of(&[pull(2, "CLOSED"), pull(1, "CLOSED")]).expect("some pull requests");
    assert_eq!(all.badge, Badge::Closed);
    assert_eq!(all.lead.number, 2);
}

#[test]
fn an_open_one_with_something_to_fix_leads_as_the_watch_focuses() {
    let pulls = [pull(3, "OPEN"), failing(pull(2, "OPEN")), pull(1, "MERGED")];
    let all = Aggregate::of(&pulls).expect("some pull requests");
    assert_eq!(all.lead.number, 2);
    // A failed check on an ended one never leads.
    let pulls = [pull(3, "OPEN"), failing(pull(2, "CLOSED"))];
    assert_eq!(Aggregate::of(&pulls).expect("some pull requests").lead.number, 3);
}

#[test]
fn the_badge_is_the_lead_s_own() {
    let mut draft = pull(5, "OPEN");
    draft.draft = true;
    let all = Aggregate::of(&[draft, pull(4, "MERGED")]).expect("some pull requests");
    assert_eq!(all.badge, Badge::Draft);
    assert_eq!(all.badge, Badge::of(&all.lead));
}

#[test]
fn one_or_none_has_no_count() {
    assert!(Aggregate::of(&[]).is_none());
    let one = Aggregate::of(&[pull(1, "OPEN")]).expect("some pull requests");
    assert_eq!(one.count(), None);
    assert_eq!(one.count_text(), None);
    let all_open = Aggregate::of(&[pull(2, "OPEN"), pull(1, "OPEN")]).expect("some pull requests");
    assert_eq!(all_open.count().as_deref(), Some("2"));
    assert_eq!(all_open.count_text().as_deref(), Some("2 pull requests open"));
}

#[test]
fn a_list_puts_the_groups_with_an_open_one_first() {
    let pulls = [pull(4, "MERGED"), pull(3, "OPEN"), pull(2, "CLOSED"), pull(1, "OPEN")];
    let mut groups = stack::groups(&pulls);
    open_first(&mut groups);
    let order: Vec<u64> = groups.iter().map(|group| group.rows[0].pull.number).collect();
    let open: Vec<bool> = groups.iter().map(|group| group.rows[0].pull.state == "OPEN").collect();
    assert_eq!(open, [true, true, false, false], "{order:?}");
}
