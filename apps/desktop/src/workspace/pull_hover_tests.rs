use nexus_pull_requests::pull_request::PullRequestStatus;

use super::{ChipText, PullHover, chip_text, lists};

/// Pull request `number` from branch `head` into `base`.
fn pull(number: u64, head: &str, base: &str) -> PullRequestStatus {
    PullRequestStatus {
        number,
        title: format!("Change {number}"),
        url: format!("https://github.com/example/repo/pull/{number}"),
        draft: false,
        state: "OPEN".into(),
        checks: vec![],
        review_decision: None,
        reviews: vec![],
        mergeable: "MERGEABLE".into(),
        host: nexus_workbench::source_host::Host::GitHub,
        head_branch: head.into(),
        base_branch: base.into(),
        comments: vec![],
    }
}

#[test]
fn one_pull_request_says_its_number_alone() {
    let pulls = vec![pull(1504, "a", "main")];
    let text = chip_text(&pulls, &pulls[0]);
    assert_eq!(text.label(), "#1504");
    assert!(!text.stacked());
    assert!(!lists(&pulls), "one pull request has no list to show");
}

#[test]
fn separate_pull_requests_say_the_lead_and_a_count_of_the_others() {
    let pulls = vec![
        pull(1501, "a", "main"),
        pull(1502, "b", "main"),
        pull(1503, "c", "main"),
        pull(1504, "d", "main"),
    ];
    let text = chip_text(&pulls, &pulls[3]);
    assert_eq!(
        text,
        ChipText::Lead {
            reference: "#1504".into(),
            others: 3
        }
    );
    assert_eq!(text.label(), "#1504 +3");
    assert!(lists(&pulls));
}

#[test]
fn one_stack_says_stack_of_its_size() {
    // main <- a <- b <- c: each merges into the one below it.
    let pulls = vec![pull(10, "a", "main"), pull(11, "b", "a"), pull(12, "c", "b")];
    let text = chip_text(&pulls, &pulls[2]);
    assert_eq!(text, ChipText::Stack { count: 3 });
    assert_eq!(text.label(), "Stack of 3");
    assert!(text.stacked());
}

#[test]
fn a_stack_beside_a_lone_pull_request_counts_them_all() {
    let pulls = vec![pull(10, "a", "main"), pull(11, "b", "a"), pull(20, "x", "main")];
    assert_eq!(chip_text(&pulls, &pulls[1]).label(), "#11 +2");
}

#[test]
fn the_list_opens_only_while_the_pointer_still_rests_on_the_chip() {
    let mut hover = PullHover::default();
    hover.chip("s", true);
    assert!(!hover.shows("s"), "it waits out the delay");
    assert!(hover.ripen("s"));
    assert!(hover.shows("s"));
    assert!(!hover.shows("other"));

    let mut passed = PullHover::default();
    passed.chip("s", true);
    passed.chip("s", false);
    assert!(!passed.ripen("s"), "the pointer passed over the chip");
}

#[test]
fn moving_from_the_chip_onto_the_list_keeps_it_open() {
    let mut hover = PullHover::default();
    hover.chip("s", true);
    hover.ripen("s");
    hover.chip("s", false);
    hover.list(true);
    assert!(!hover.settle(), "the pointer reached the list in time");
    assert!(hover.shows("s"));
    hover.list(false);
    assert!(hover.settle(), "on neither: it closes");
    assert!(!hover.shows("s"));
}

#[test]
fn a_press_closes_it_and_another_chip_starts_over() {
    let mut hover = PullHover::default();
    hover.chip("s", true);
    hover.ripen("s");
    hover.dismiss();
    assert!(!hover.shows("s"));
    hover.chip("t", true);
    assert!(!hover.ripen("s"), "a late delay for the chip it left opens nothing");
    assert!(hover.ripen("t"));
}
