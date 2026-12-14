use core::prelude::v1::test;

use super::*;

#[test]
fn only_a_checked_setup_runs_in_the_cloud_by_default() {
    assert_eq!(default_for(false, Some(SetupStatus::Ok), false), RunDefault::Cloud);
    for status in [
        None,
        Some(SetupStatus::Unknown),
        Some(SetupStatus::Verifying),
        Some(SetupStatus::Failed),
    ] {
        assert_eq!(
            default_for(false, status, false),
            RunDefault::Here(Why::NotReady),
            "{status:?}"
        );
    }
}

#[test]
fn offline_and_a_kept_pick_run_here() {
    assert_eq!(
        default_for(true, Some(SetupStatus::Ok), false),
        RunDefault::Here(Why::Offline),
        "nothing starts in the cloud offline, and nothing waits to"
    );
    assert_eq!(
        default_for(false, Some(SetupStatus::Ok), true),
        RunDefault::Here(Why::Kept)
    );
    assert_eq!(
        default_for(true, Some(SetupStatus::Ok), true),
        RunDefault::Here(Why::Kept),
        "the person's pick wins"
    );
}

/// A project whose setup is not checked says where its new sessions run until it is, and offers the way to its
/// setup page. Offline and a kept pick have no setup page to open.
#[test]
fn a_setup_not_checked_says_where_sessions_run_until_it_is() {
    assert_eq!(
        why_line(Why::NotReady),
        "New sessions run on this computer until its setup is checked"
    );
    assert_eq!(why_action(Why::NotReady), Some("Open Setup"));
    assert_eq!(why_action(Why::Offline), None, "the page does not load offline");
    assert_eq!(why_action(Why::Kept), None, "nothing to fix: the person picked here");
}

#[test]
fn the_chip_names_the_project() {
    let project = InProject {
        id: "prj_abcdefabcdef".into(),
        name: "Checkout".into(),
        repo: None,
        keys: Vec::new(),
    };
    assert_eq!(chip_label(&project), "Checkout's default");
    assert!(why_line(Why::NotReady).contains("setup"));
    assert!(why_line(Why::Offline).contains("reached"));
}
