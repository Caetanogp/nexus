use core::prelude::v1::test;

use super::*;

#[test]
fn a_gateway_project_runs_in_the_cloud_by_default_whatever_its_setup() {
    assert_eq!(default_for(false, false, false), RunDefault::Cloud);
}

#[test]
fn offline_and_a_kept_pick_run_here() {
    assert_eq!(
        default_for(true, false, false),
        RunDefault::Here(Why::Offline),
        "nothing starts in the cloud offline, and nothing waits to"
    );
    assert_eq!(default_for(false, true, false), RunDefault::Here(Why::Kept));
    assert_eq!(default_for(false, false, true), RunDefault::Here(Why::CloudOff));
    assert_eq!(
        default_for(true, true, true),
        RunDefault::Here(Why::Kept),
        "the person's pick wins"
    );
}

#[test]
fn the_chip_names_the_project_and_the_lines_say_why() {
    let project = InProject {
        id: "prj_abcdefabcdef".into(),
        name: "Checkout".into(),
        repo: None,
        keys: Vec::new(),
    };
    assert_eq!(chip_label(&project), "Checkout's default");
    assert!(why_line(Why::Offline).contains("reached"));
    assert!(why_line(Why::Kept).contains("You set"));
    for why in [Why::Offline, Why::Kept, Why::CloudOff] {
        assert!(!why_line(why).contains("setup"), "setup never keeps a session here");
    }
}
