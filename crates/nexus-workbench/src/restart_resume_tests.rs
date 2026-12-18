use super::*;
use crate::event::Decision;

const MIN: i64 = 60 * 1000;
/// A fixed clock: every event below happens minutes before it.
const NOW: i64 = 1_000 * 60 * MIN;

/// A session log built in order, each event `minutes_ago` before [`NOW`].
#[derive(Default)]
struct Log(Vec<StoredEvent>);

impl Log {
    fn at(mut self, minutes_ago: i64, event: WbEvent) -> Log {
        let seq = self.0.len() as i64 + 1;
        self.0.push(StoredEvent {
            thread_id: "t".into(),
            seq,
            at: NOW - minutes_ago * MIN,
            event,
        });
        self
    }
    fn person(self, minutes_ago: i64) -> Log {
        self.at(minutes_ago, user("Fix the bug."))
    }
    fn work(self, minutes_ago: i64) -> Log {
        self.at(minutes_ago, WbEvent::TurnStart { turn_id: "u".into() }).at(
            minutes_ago,
            WbEvent::Text {
                id: "m".into(),
                text: "Working.".into(),
                parent: None,
            },
        )
    }
    fn cut(self, minutes_ago: i64, by: Cut) -> Log {
        self.at(minutes_ago, end(TurnStatus::Interrupted))
            .at(minutes_ago, cut_row(by))
    }
    /// Nexus resumed the turn: its notice stands for the Continue the agent read.
    fn resumed(self, minutes_ago: i64) -> Log {
        let row = NoticeKind::Resumed {
            after: Resumed::Restart,
        }
        .notice("Back again.");
        self.at(minutes_ago, row)
    }
    /// As an older host logged a resume: a notice with no kind, then the Continue as a `User` row.
    fn resumed_by_older_host(self, minutes_ago: i64) -> Log {
        self.at(minutes_ago, WbEvent::notice("Nexus restarted; resuming your turn."))
            .at(minutes_ago, user("Continue where you left off."))
    }
    fn decide(&self, halted: bool) -> bool {
        should_resume(&self.0, halted, NOW)
    }
}

fn user(text: &str) -> WbEvent {
    WbEvent::User {
        text: text.into(),
        images: Vec::new(),
        from: None,
        inbox_ids: vec![],
    }
}

fn end(status: TurnStatus) -> WbEvent {
    WbEvent::TurnEnd {
        turn_id: "u".into(),
        status,
        cost_usd: None,
        duration_ms: 0,
        error: None,
        cursor: None,
    }
}

/// A cut's notice, in words no reader knows: only its kind says what it is.
fn cut_row(by: Cut) -> WbEvent {
    NoticeKind::Cut { by }.notice("The turn stopped here.")
}

#[test]
fn resumes_a_turn_cut_by_either_kind_of_restart() {
    // Hard death: `recover` ended the turn at startup.
    assert!(Log::default().person(30).work(5).cut(0, Cut::Closed).decide(false));
    // Clean stop: the host ended it as it quit, or as its machine shut down.
    assert!(Log::default().person(30).work(5).cut(4, Cut::Quit).decide(false));
    assert!(Log::default().person(30).work(5).cut(4, Cut::MachineStop).decide(false));
    // An approval that expired with the turn does not count as the agent's work, nor as a message.
    let expired = WbEvent::ApprovalResolved {
        request_id: "r".into(),
        decision: Decision::Expired,
        message: None,
    };
    assert!(
        Log::default()
            .person(30)
            .work(5)
            .at(0, expired)
            .cut(0, Cut::Closed)
            .decide(false)
    );
    // A log from before kinds says it in words.
    let older = Log::default()
        .person(30)
        .work(5)
        .at(4, end(TurnStatus::Interrupted))
        .at(4, WbEvent::notice("Stopped when Nexus quit."));
    assert!(older.decide(false));
}

/// An approval holds the machine, so a turn may wait hours for the person. A stop that expires it cuts a turn that
/// worked until then: the turn resumes, and its agent asks again. A crash's expiry comes at the next start instead,
/// so it does not move the turn's last work.
#[test]
fn a_turn_that_waited_long_for_an_approval_resumes_after_the_stop() {
    let asked = |log: Log, minutes_ago| {
        log.at(
            minutes_ago,
            WbEvent::Approval {
                request_id: "r".into(),
                tool_use_id: None,
                tool: "Bash".into(),
                input: serde_json::json!({ "command": "make" }),
                description: None,
                suggestions: Vec::new(),
                parent: None,
            },
        )
    };
    let expired = WbEvent::ApprovalResolved {
        request_id: "r".into(),
        decision: Decision::Expired,
        message: None,
    };
    let waited = || asked(Log::default().person(200).work(190), 180);
    assert!(waited().at(1, expired.clone()).cut(1, Cut::MachineStop).decide(false));
    assert!(waited().at(1, expired.clone()).cut(1, Cut::Quit).decide(false));
    assert!(!waited().at(0, expired.clone()).cut(0, Cut::Closed).decide(false));
    // Answered before the stop: the turn's work is what came after.
    let answered = WbEvent::ApprovalResolved {
        request_id: "r".into(),
        decision: Decision::Allow,
        message: None,
    };
    assert!(!waited().at(170, answered).cut(1, Cut::MachineStop).decide(false));
}

#[test]
fn never_resumes_a_turn_the_person_stopped() {
    assert!(!Log::default().person(30).work(5).cut(0, Cut::Closed).decide(true));
    // An Interrupt with no restart: the turn ended with no restart notice.
    assert!(
        !Log::default()
            .person(30)
            .work(5)
            .at(4, end(TurnStatus::Interrupted))
            .decide(false)
    );
}

#[test]
fn resumes_only_a_turn_that_was_still_cut() {
    // The turn finished before the restart.
    assert!(
        !Log::default()
            .person(30)
            .work(5)
            .at(5, end(TurnStatus::Completed))
            .at(0, cut_row(Cut::Quit))
            .decide(false)
    );
    // The person wrote after the cut.
    assert!(
        !Log::default()
            .person(30)
            .work(5)
            .cut(4, Cut::Quit)
            .person(2)
            .decide(false)
    );
    // No turn at all.
    assert!(!Log::default().decide(false));
    assert!(!Log::default().person(1).at(0, cut_row(Cut::Closed)).decide(false));
}

#[test]
fn leaves_an_old_cut_turn_alone() {
    assert!(Log::default().person(200).work(110).cut(0, Cut::Closed).decide(false));
    // Stopped mid-turn and woken hours later.
    assert!(!Log::default().person(200).work(130).cut(130, Cut::Quit).decide(false));
}

#[test]
fn does_not_loop_when_the_resumed_turn_dies_again() {
    // It died again a minute after the resume: no second resume.
    let quick = Log::default().person(60).work(50).cut(6, Cut::Quit).resumed(6).work(5);
    assert!(!quick.cut(0, Cut::Closed).decide(false));
    // It worked half an hour first: one more resume.
    let long = Log::default()
        .person(60)
        .work(50)
        .cut(40, Cut::Quit)
        .resumed(40)
        .work(8);
    assert!(long.cut(0, Cut::Closed).decide(false));
    // At most three between two of the person's messages.
    let thrice = Log::default()
        .person(100)
        .work(90)
        .cut(80, Cut::Quit)
        .resumed(80)
        .work(60)
        .cut(55, Cut::Quit)
        .resumed(55)
        .work(40)
        .cut(30, Cut::Quit)
        .resumed(30)
        .work(10);
    assert!(!thrice.cut(0, Cut::Closed).decide(false));
    // The person's own message starts the count again.
    let thrice = Log::default()
        .person(100)
        .work(90)
        .cut(80, Cut::Quit)
        .resumed(80)
        .work(60)
        .cut(55, Cut::Quit)
        .resumed(55)
        .work(40)
        .cut(30, Cut::Quit)
        .resumed(30)
        .person(20)
        .work(10);
    assert!(thrice.cut(0, Cut::Closed).decide(false));
}

#[test]
fn a_crash_resumes_within_the_same_limits() {
    let crash = |log: &Log| should_resume_crash(&log.0, false, NOW);
    let crashed = |log: Log, minutes_ago| {
        log.at(minutes_ago, end(TurnStatus::Interrupted))
            .at(minutes_ago, crash_notice("Claude Code"))
    };
    // The first crash after the person's message resumes, unless the person halted the session.
    let first = Log::default().person(30).work(5);
    assert!(crash(&first));
    assert!(!should_resume_crash(&first.0, true, NOW));
    // The resumed turn crashed again a minute later: the crash shows.
    assert!(!crash(&crashed(Log::default().person(30).work(5), 1).work(0)));
    // It worked a while first: one more resume.
    assert!(crash(&crashed(Log::default().person(30).work(25), 20).work(1)));
    // A crash's resume and a restart's resume count together, three at most between two of the person's messages.
    let three = crashed(
        crashed(Log::default().person(90).work(80), 70)
            .work(60)
            .cut(50, Cut::Quit)
            .resumed(50),
        30,
    );
    assert!(!crash(&three.work(5)));
    // The person's message starts the count again.
    let three = crashed(
        crashed(Log::default().person(90).work(80), 70)
            .work(60)
            .cut(50, Cut::Quit)
            .resumed(50),
        30,
    );
    assert!(crash(&three.person(10).work(5)));
}

#[test]
fn a_crash_resume_counts_as_a_resume_for_a_restart() {
    // A crash resumed the turn a minute ago, then the machine died: no resume on top.
    let log = Log::default()
        .person(30)
        .work(5)
        .at(1, end(TurnStatus::Interrupted))
        .at(1, crash_notice("Codex"))
        .work(1)
        .cut(0, Cut::Closed);
    assert!(!log.decide(false));
    // A log written before the exit code left the notice, with its Continue row, still counts its resume.
    let older = Log::default()
        .person(30)
        .work(5)
        .at(1, end(TurnStatus::Interrupted))
        .at(
            1,
            WbEvent::notice("Codex stopped unexpectedly (exit 1). Resuming your turn."),
        )
        .at(1, user("Continue where you left off."))
        .work(1)
        .cut(0, Cut::Closed);
    assert!(!older.decide(false));
}

/// An older host logged each resume's Continue as a `User` row: that row is not the person's message, so the count
/// still stops at three. The person's own Continue, later in the turn, is theirs and starts it again.
#[test]
fn an_older_hosts_continue_row_does_not_start_the_count_again() {
    let thrice = |resumed: fn(Log, i64) -> Log| {
        let log = Log::default().person(100).work(90).cut(80, Cut::Quit);
        let log = resumed(log, 80).work(60).cut(55, Cut::Quit);
        let log = resumed(log, 55).work(40).cut(30, Cut::Quit);
        resumed(log, 30)
    };
    assert!(
        !thrice(Log::resumed_by_older_host)
            .work(10)
            .cut(0, Cut::Closed)
            .decide(false)
    );
    // Today's log: the person clicked Continue in the resumed turn.
    let clicked = thrice(Log::resumed).work(20).at(15, user(CONTINUE)).work(10);
    assert!(clicked.cut(0, Cut::Closed).decide(false));
}

#[test]
fn a_resume_says_what_restarted() {
    let after = |log: &Log| match resume_notice(&log.0).notice_kind() {
        Some(NoticeKind::Resumed { after }) => after,
        kind => panic!("not a resume: {kind:?}"),
    };
    let machine = Log::default().person(30).work(5).cut(1, Cut::MachineStop);
    assert_eq!(after(&machine), Resumed::MachineRestart);
    // The machine stopped once before, and the app quit this time.
    let quit = machine.resumed(1).work(1).cut(0, Cut::Quit);
    assert_eq!(after(&quit), Resumed::Restart);
}
