use nexus_workbench::awake::Hold;

use super::*;
use core::prelude::v1::test;

fn kept(activity: Activity, title: &str, session: &str, ends_at: Option<i64>) -> Kept {
    Kept {
        hold: Hold {
            thread: "t".into(),
            session: session.into(),
            activity,
            title: title.into(),
            since: None,
            until: None,
        },
        ends_at,
    }
}

#[test]
fn the_app_row_says_what_is_on() {
    let mut settings = Settings::default();
    assert!(summary(&settings).starts_with("On for all agent work."));
    let mut options = KeepAwake {
        wakeups: false,
        subagents: false,
        linked: false,
        ..KeepAwake::default()
    };
    settings.keep_awake_options = Some(options);
    assert!(
        summary(&settings).starts_with("On for turns and approvals, background commands."),
        "{}",
        summary(&settings)
    );
    options.turns = false;
    options.commands = false;
    settings.keep_awake_options = Some(options);
    assert!(summary(&settings).starts_with("On, but no activity counts."));
    settings.keep_awake = Some(false);
    assert!(summary(&settings).starts_with("Off"));
}

#[test]
fn a_hold_reads_as_what_it_is_its_session_and_the_time_left() {
    let command = kept(Activity::Command, "cargo test", "Fix CI", Some(114 * 60_000));
    assert_eq!(
        nexus_desktop_keep_awake::describe(&command, 0),
        "Background command cargo test in Fix CI · 1 h 54 min left"
    );
    let wake = kept(
        Activity::Wakeup,
        "watching CI run",
        "Watch the deploy",
        Some(9 * 60_000 + 1),
    );
    assert_eq!(
        nexus_desktop_keep_awake::describe(&wake, 0),
        "A wake-up in Watch the deploy · 9 min left"
    );
    let turn = kept(Activity::Turn, "", "", None);
    assert_eq!(nexus_desktop_keep_awake::describe(&turn, 0), "A turn");
    let chat = kept(Activity::Turn, "A chat request", "", Some(10));
    assert_eq!(
        nexus_desktop_keep_awake::describe(&chat, 20),
        "A chat request · under a minute left"
    );
}

#[test]
fn limits_name_their_setting() {
    let mut options = KeepAwake::default();
    for (limit, minutes) in Limit::ALL.into_iter().zip([30, 60, 90]) {
        limit.set(&mut options, minutes);
        assert_eq!(limit.get(&options), minutes);
    }
    assert_eq!(
        (options.task_minutes, options.session_minutes, options.total_minutes),
        (30, 60, 90)
    );
}
