use super::*;

const MIN: i64 = 60_000;

fn hold(thread: &str, activity: Activity, since: Option<i64>) -> Hold {
    Hold {
        thread: thread.into(),
        session: String::new(),
        activity,
        title: format!("{activity:?}"),
        since,
        until: None,
    }
}

fn local(holds: &[Hold]) -> Vec<Read> {
    holds
        .iter()
        .map(|hold| Read {
            hold: hold.clone(),
            remote: false,
        })
        .collect()
}

fn kept(gate: &mut Gate, holds: &[Hold], options: &KeepAwake, now: i64) -> Vec<Activity> {
    gate.apply(local(holds), options, &Sessions::new(), now)
        .into_iter()
        .map(|kept| kept.hold.activity)
        .collect()
}

#[test]
fn the_scope_drops_kinds_that_are_off_and_remote_work_when_remote_is_off() {
    let options = KeepAwake {
        wakeups: false,
        remote: false,
        ..KeepAwake::default()
    };
    let mut gate = Gate::default();
    let holds = [hold("a", Activity::Wakeup, None), hold("a", Activity::Turn, None)];
    assert_eq!(kept(&mut gate, &holds, &options, 0), vec![Activity::Turn]);
    let remote = vec![Read {
        hold: hold("r", Activity::Turn, None),
        remote: true,
    }];
    assert!(gate.apply(remote, &options, &Sessions::new(), 0).is_empty());
}

#[test]
fn a_sessions_own_choice_wins_over_the_scope_but_not_the_limits() {
    let options = KeepAwake {
        wakeups: false,
        task_minutes: 30,
        ..KeepAwake::default()
    };
    let mut sessions = Sessions::new();
    sessions.insert("always".into(), SessionAwake::Always);
    sessions.insert("never".into(), SessionAwake::Never);
    let holds = [
        hold("always", Activity::Wakeup, None),
        hold("always", Activity::Command, Some(0)),
        hold("never", Activity::Turn, None),
        hold("plain", Activity::Wakeup, None),
    ];
    let mut gate = Gate::default();
    let kept: Vec<(String, Activity)> = gate
        .apply(local(&holds), &options, &sessions, 0)
        .into_iter()
        .map(|kept| (kept.hold.thread, kept.hold.activity))
        .collect();
    assert_eq!(
        kept,
        vec![
            ("always".to_string(), Activity::Wakeup),
            ("always".to_string(), Activity::Command)
        ]
    );
    // Always still lets a task go at its limit.
    let late = gate.apply(local(&holds), &options, &sessions, 30 * MIN);
    assert_eq!(late.len(), 1);
    assert_eq!(late[0].hold.activity, Activity::Wakeup);
}

#[test]
fn a_task_past_its_limit_stops_holding_and_others_keep_holding() {
    let options = KeepAwake {
        task_minutes: 30,
        session_minutes: 0,
        ..KeepAwake::default()
    };
    let mut gate = Gate::default();
    let old = hold("a", Activity::Command, Some(0));
    let fresh = hold("b", Activity::Subagent, Some(25 * MIN));
    let holds = [old.clone(), fresh.clone()];
    let now = 29 * MIN;
    let first = gate.apply(local(&holds), &options, &Sessions::new(), now);
    assert_eq!(first.len(), 2);
    assert_eq!(first[0].ends_at, Some(30 * MIN));
    assert_eq!(kept(&mut gate, &holds, &options, 30 * MIN), vec![Activity::Subagent]);
    // A turn has no task limit.
    let turn = [hold("a", Activity::Turn, Some(0))];
    assert_eq!(kept(&mut gate, &turn, &options, 600 * MIN), vec![Activity::Turn]);
}

#[test]
fn a_task_nobody_saw_start_counts_from_when_the_gate_first_saw_it() {
    let options = KeepAwake {
        task_minutes: 30,
        ..KeepAwake::default()
    };
    let mut gate = Gate::default();
    let unseen = [hold("a", Activity::Command, None)];
    assert_eq!(kept(&mut gate, &unseen, &options, 100 * MIN).len(), 1);
    assert_eq!(kept(&mut gate, &unseen, &options, 129 * MIN).len(), 1);
    assert!(kept(&mut gate, &unseen, &options, 130 * MIN).is_empty());
}

#[test]
fn a_session_past_its_limit_lets_go_until_it_rests_five_minutes() {
    let options = KeepAwake {
        task_minutes: 0,
        session_minutes: 60,
        ..KeepAwake::default()
    };
    let mut gate = Gate::default();
    let turn = [hold("a", Activity::Turn, None)];
    let other = [hold("a", Activity::Turn, None), hold("b", Activity::Turn, None)];
    // The worker reads every few seconds: here, every minute.
    for minute in 0..30 {
        assert_eq!(kept(&mut gate, &turn, &options, minute * MIN).len(), 1);
    }
    // Session b starts later: its own clock.
    for minute in 30..60 {
        assert_eq!(kept(&mut gate, &other, &options, minute * MIN).len(), 2);
    }
    let at_limit = gate.apply(local(&other), &options, &Sessions::new(), 60 * MIN);
    assert_eq!(at_limit.len(), 1);
    assert_eq!(at_limit[0].hold.thread, "b");
    // Still working: still let go. A rest of five minutes starts a new clock.
    assert_eq!(kept(&mut gate, &turn, &options, 64 * MIN).len(), 0);
    assert!(kept(&mut gate, &[], &options, 65 * MIN).is_empty());
    assert_eq!(kept(&mut gate, &turn, &options, 71 * MIN).len(), 1);
}

#[test]
fn all_work_together_lets_go_until_nothing_holds() {
    let options = KeepAwake {
        task_minutes: 0,
        session_minutes: 0,
        total_minutes: 120,
        ..KeepAwake::default()
    };
    let mut gate = Gate::default();
    let turn = [hold("a", Activity::Turn, None)];
    assert_eq!(kept(&mut gate, &turn, &options, 0).len(), 1);
    assert!(kept(&mut gate, &turn, &options, 120 * MIN).is_empty());
    // The work goes on: the computer may still sleep.
    assert!(kept(&mut gate, &turn, &options, 121 * MIN).is_empty());
    assert!(kept(&mut gate, &[], &options, 122 * MIN).is_empty());
    assert_eq!(kept(&mut gate, &turn, &options, 123 * MIN).len(), 1);
}

#[test]
fn let_it_sleep_releases_what_holds_now_and_new_work_holds_again() {
    let options = KeepAwake::default();
    let mut gate = Gate::default();
    let command = hold("a", Activity::Command, Some(0));
    let now = gate.apply(local(std::slice::from_ref(&command)), &options, &Sessions::new(), 0);
    gate.sleep(&now);
    assert!(kept(&mut gate, std::slice::from_ref(&command), &options, 1).is_empty());
    let next = hold("a", Activity::Command, Some(2));
    assert_eq!(kept(&mut gate, &[command.clone(), next], &options, 2).len(), 1);
    // Once the released work ends, the same work holds again if it comes back.
    assert!(kept(&mut gate, &[], &options, 3).is_empty());
    assert_eq!(kept(&mut gate, &[command], &options, 4).len(), 1);
}

#[test]
fn a_wake_up_ends_at_its_grace_or_the_session_limit_whichever_is_first() {
    let options = KeepAwake {
        session_minutes: 60,
        ..KeepAwake::default()
    };
    let mut gate = Gate::default();
    let wake = Hold {
        until: Some(90 * MIN),
        ..hold("a", Activity::Wakeup, Some(0))
    };
    let kept = gate.apply(local(&[wake]), &options, &Sessions::new(), 0);
    assert_eq!(kept[0].ends_at, Some(60 * MIN));
}
