use super::*;
use core::prelude::v1::test;

fn holds(count: usize, notable: bool) -> Holds {
    Holds { count, notable }
}

#[test]
fn agents_and_side_chats_always_show_the_rest_only_with_rows() {
    assert!(shows(Section::Agents, holds(0, false)));
    assert!(shows(Section::SideChats, holds(0, false)));
    assert!(!shows(Section::Commands, holds(0, false)));
    assert!(!shows(Section::PullRequests, holds(0, false)));
    assert!(shows(Section::Commands, holds(1, false)));
    assert!(shows(Section::PullRequests, holds(2, false)));
}

#[test]
fn sections_open_by_what_they_hold_until_the_person_folds_them() {
    assert!(is_open(Section::Agents, holds(1, false), None));
    assert!(!is_open(Section::Commands, holds(2, false), None), "no port: folded");
    assert!(is_open(Section::Commands, holds(2, true), None), "a port: open");
    assert!(!is_open(Section::PullRequests, holds(1, false), None));
    assert!(is_open(Section::PullRequests, holds(1, true), None), "a fix: open");
    assert!(!is_open(Section::SideChats, holds(0, false), None));
    assert!(is_open(Section::SideChats, holds(3, false), None));
    assert!(
        !is_open(Section::Agents, holds(1, false), Some(false)),
        "the person's fold wins"
    );
    assert!(is_open(Section::Commands, holds(2, false), Some(true)));
}

#[test]
fn pull_requests_label_counts() {
    assert_eq!(Section::PullRequests.label(1), "Pull request");
    assert_eq!(Section::PullRequests.label(3), "Pull requests");
    assert_eq!(Section::Commands.label(0), "Commands");
}

#[test]
fn key_hints_name_stop_only_with_commands() {
    assert!(key_hints(true).ends_with("S stop"));
    assert!(!key_hints(false).contains("stop"));
}
