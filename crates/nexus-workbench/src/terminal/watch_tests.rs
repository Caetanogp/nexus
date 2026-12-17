use super::*;
use crate::terminal::tests::test_terminals;

fn exit(name: &str, status: &str, exit_code: Option<u32>) -> WatchExit {
    WatchExit {
        scope: "s".into(),
        thread: "t".into(),
        id: "cmd-1".into(),
        status: status.into(),
        exit_code,
        name: notice_name(name),
    }
}

/// A notice that never matches the texts other notice readers look for ([`Workbench::steer_notice`]), in sentences
/// of 20 words or fewer. `crew_fold::PROCESS_ENDED` lists whole texts; these all carry an id, so none can equal one.
fn assert_readable_and_unmatched(text: &str) {
    assert!(!text.starts_with(crate::moving::MOVED), "{text}");
    assert!(!text.contains("compacted the conversation"), "{text}");
    for sentence in text.split(". ") {
        assert!(sentence.split_whitespace().count() <= 20, "{sentence}");
    }
}

#[test]
fn notice_name_keeps_one_clean_line_of_at_most_sixty_characters() {
    // A multi-line command: its first line.
    assert_eq!(notice_name("cargo build\ncargo test"), "cargo build");
    // ESC and CR become spaces, and the runs of whitespace one space.
    assert_eq!(notice_name("\u{1b}[31mred\r  build\t\u{7}done"), "[31mred build done");
    // Invisible and text-direction characters become spaces too.
    assert_eq!(notice_name("build\u{202E}x\u{200B}y"), "build x y");
    assert_eq!(notice_name("\u{FEFF}a\u{2066}b\u{2069}\u{200F}"), "a b");
    // 200 characters: the first 60, then "...".
    let long = "a".repeat(200);
    assert_eq!(notice_name(&long), format!("{}...", "a".repeat(60)));
    // Multi-byte characters are cut between characters, never inside one.
    let wide = "\u{1f600}".repeat(61);
    assert_eq!(notice_name(&wide), format!("{}...", "\u{1f600}".repeat(60)));
    // A double quote cannot close the quotes around the name.
    assert_eq!(notice_name("echo \"hi\""), "echo 'hi'");
    // Nothing left: no name.
    assert_eq!(notice_name(""), "");
    assert_eq!(notice_name(" \r\n second line"), "");
}

#[test]
fn the_notice_names_the_command_and_says_how_it_ended() {
    let cases = [
        (
            exit("cargo build", "completed", Some(0)),
            "The watched command \"cargo build\" (cmd-1) exited with code 0. Read its output with terminal_read.",
        ),
        (
            exit("release build", "failed", Some(101)),
            "The watched command \"release build\" (cmd-1) exited with code 101. Read its output with terminal_read.",
        ),
        // The person's Stop: killed by a signal, which the PTY reports as code 1.
        (
            exit("sleep 600", "interrupted", Some(1)),
            "The watched command \"sleep 600\" (cmd-1) was stopped. Read its output with terminal_read.",
        ),
        // Ctrl-C from `terminal_interrupt`: the command's own exit.
        (
            exit("sleep 600", "failed", Some(130)),
            "The watched command \"sleep 600\" (cmd-1) exited with code 130. Read its output with terminal_read.",
        ),
        (
            exit("cargo build", "failed", None),
            "The watched command \"cargo build\" (cmd-1) ended without an exit code. Read its output with terminal_read.",
        ),
        (
            exit("Private terminal", "failed", Some(2)),
            "The watched command \"Private terminal\" (cmd-1) exited with code 2. Read its output with terminal_read.",
        ),
        (
            exit("", "completed", Some(0)),
            "The watched command cmd-1 exited with code 0. Read its output with terminal_read.",
        ),
    ];
    for (exit, expected) in cases {
        let text = format_notice(&exit);
        assert_eq!(text, expected);
        assert_readable_and_unmatched(&text);
    }
}

#[test]
fn undelivered_row_states_the_facts_and_matches_no_other_notice_reader() {
    let text = undelivered_notice(&exit("cargo build", "failed", Some(2)));
    assert_eq!(
        text,
        "The watched command \"cargo build\" (cmd-1) exited with code 2. The agent was not told: the session was halted \
         or its agent was not running. Send a message to tell it."
    );
    let private = undelivered_notice(&exit("Private terminal", "interrupted", Some(1)));
    assert_eq!(
        private,
        "The watched command \"Private terminal\" (cmd-1) was stopped. The agent was not told: the session was halted \
         or its agent was not running. Send a message to tell it."
    );
    let no_code = undelivered_notice(&exit("cargo build", "failed", None));
    assert!(no_code.starts_with("The watched command \"cargo build\" (cmd-1) ended without an exit code. "));
    for text in [&text, &private, &no_code, &BUDGET_SPENT.to_string()] {
        assert_readable_and_unmatched(text);
    }
}

#[test]
fn the_notice_takes_the_name_the_agent_may_see() {
    let terminals = test_terminals("", &["t", "t2", "t3"]);
    let entry = staged(&terminals, "t");
    assert!(end(&entry));
    assert_eq!(entry.take_watch_exit().expect("due").name, "echo hi");

    let renamed = staged(&terminals, "t2");
    renamed.state().info.name = "nightly build".into();
    assert!(end(&renamed));
    assert_eq!(renamed.take_watch_exit().expect("due").name, "nightly build");

    let private = staged(&terminals, "t3");
    private.state().info.private = true;
    assert!(end(&private));
    assert_eq!(private.take_watch_exit().expect("due").name, "Private terminal");
}

#[test]
fn budget_caps_at_a_set_number_refunds_matching_epoch_and_resets() {
    let mut budget = Budget::default();
    let limit = WatchNoticeLimit::try_from(Some(10)).expect("valid cap");
    let mut last_epoch = 0;
    for _ in 0..10 {
        let Slot::Taken(epoch) = budget.try_take("t", limit) else {
            panic!("within budget");
        };
        last_epoch = epoch;
    }
    // The period's first drop is noted once; later drops are not.
    assert_eq!(budget.try_take("t", limit), Slot::FirstDrop);
    assert_eq!(budget.try_take("t", limit), Slot::Dropped);
    budget.refund("t", last_epoch);
    assert_eq!(budget.try_take("t", limit), Slot::Taken(last_epoch));
    assert_eq!(budget.try_take("t", limit), Slot::Dropped);
    budget.reset("t");
    // Stale refund from the old epoch does nothing.
    budget.refund("t", last_epoch);
    for _ in 0..10 {
        assert!(matches!(budget.try_take("t", limit), Slot::Taken(_)));
    }
    // A new period notes its first drop again.
    assert_eq!(budget.try_take("t", limit), Slot::FirstDrop);
    assert_eq!(budget.try_take("t", limit), Slot::Dropped);
}

#[test]
fn a_drop_at_a_different_cap_is_noted_again() {
    let mut budget = Budget::default();
    let cap = |n| WatchNoticeLimit::try_from(Some(n)).expect("valid cap");
    assert!(matches!(budget.try_take("t", cap(1)), Slot::Taken(_)));
    assert_eq!(budget.try_take("t", cap(1)), Slot::FirstDrop);
    assert_eq!(budget.try_take("t", cap(1)), Slot::Dropped);
    assert!(matches!(budget.try_take("t", cap(3)), Slot::Taken(_)));
    assert_eq!(budget.try_take("t", cap(2)), Slot::FirstDrop);
    assert_eq!(budget.try_take("t", cap(2)), Slot::Dropped);
}

/// No limit unless the person sets one: an agent that ends its turn to wait for a command is always woken by its exit.
#[test]
fn the_default_budget_has_no_cap() {
    assert_eq!(WatchNoticeLimit::default(), WatchNoticeLimit::UNLIMITED);
    let mut budget = Budget::default();
    for _ in 0..=WatchNoticeLimit::MAX {
        assert!(matches!(
            budget.try_take("t", WatchNoticeLimit::default()),
            Slot::Taken(_)
        ));
    }
}

#[test]
fn unlimited_budget_keeps_sending_past_the_largest_configurable_cap() {
    let mut budget = Budget::default();
    for _ in 0..=WatchNoticeLimit::MAX {
        assert!(matches!(
            budget.try_take("t", WatchNoticeLimit::UNLIMITED),
            Slot::Taken(_)
        ));
    }
}

#[test]
fn the_budget_row_is_short_and_matches_no_other_notice_reader() {
    assert!(!BUDGET_SPENT.starts_with("Watched ") && !BUDGET_SPENT.starts_with("The watched "));
    assert!(!BUDGET_SPENT.starts_with(crate::moving::MOVED));
    assert!(!BUDGET_SPENT.contains("compacted the conversation"));
    for sentence in BUDGET_SPENT.split(". ") {
        assert!(sentence.split_whitespace().count() <= 20, "{sentence}");
    }
}

#[tokio::test]
async fn exits_are_delivered_one_at_a_time_in_the_order_they_ended() {
    let threads = ["t1", "t2", "t3", "t4", "t5"];
    let terminals = test_terminals("", &threads);
    let (sent, mut heard) = tokio::sync::mpsc::unbounded_channel();
    terminals.on_exit(Arc::new(move |entry: Arc<Execution>| {
        let _ = sent.send(entry.thread.clone());
    }));
    let runtime = tokio::runtime::Handle::current();
    for thread in threads {
        let entry = staged(&terminals, thread);
        let mut state = entry.state();
        assert!(state.watch.exit());
        entry.notify_exit(Some(&runtime));
    }
    for thread in threads {
        assert_eq!(heard.recv().await.as_deref(), Some(thread));
    }
}

/// Queues an exit for each thread, as an exit does, while holding its state lock.
fn exit_all(terminals: &Terminals, threads: &[&str], runtime: Option<&tokio::runtime::Handle>) {
    for thread in threads {
        let entry = staged(terminals, thread);
        let mut state = entry.state();
        assert!(state.watch.exit());
        entry.notify_exit(runtime);
    }
}

#[tokio::test]
async fn a_delivery_that_panics_is_skipped_and_the_rest_still_arrive_in_order() {
    let terminals = test_terminals("", &["A", "B", "C", "D"]);
    let (sent, mut heard) = tokio::sync::mpsc::unbounded_channel();
    terminals.on_exit(Arc::new(move |entry: Arc<Execution>| {
        assert_ne!(entry.thread, "A", "delivery of A panics");
        let _ = sent.send(entry.thread.clone());
    }));
    let runtime = tokio::runtime::Handle::current();
    exit_all(&terminals, &["A", "B", "C"], Some(&runtime));
    assert_eq!(heard.recv().await.as_deref(), Some("B"));
    assert_eq!(heard.recv().await.as_deref(), Some("C"));
    // The turn is not poisoned: a later exit is delivered too.
    exit_all(&terminals, &["D"], Some(&runtime));
    assert_eq!(heard.recv().await.as_deref(), Some("D"));
}

#[test]
fn without_a_runtime_a_plain_thread_delivers_the_exit_outside_tokio() {
    let terminals = test_terminals("", &["t"]);
    let (sent, heard) = std::sync::mpsc::channel();
    terminals.on_exit(Arc::new(move |entry: Arc<Execution>| {
        let outside_tokio = tokio::runtime::Handle::try_current().is_err();
        let _ = sent.send((entry.thread.clone(), outside_tokio));
    }));
    exit_all(&terminals, &["t"], None);
    let heard = heard.recv_timeout(std::time::Duration::from_secs(10));
    assert_eq!(heard, Ok(("t".to_string(), true)));
}

#[test]
fn unsupported_error_names_the_steering_agents() {
    let error = unsupported_error();
    assert!(error.starts_with("terminal_watch_unsupported:"));
    for agent in ["Claude Code", "Codex"] {
        assert!(error.contains(agent), "{error}");
    }
    #[cfg(feature = "opencode")]
    assert!(error.contains("OpenCode"), "{error}");
    assert!(!error.contains("Grok"), "{error}");
    assert!(!error.contains("Antigravity"), "{error}");
    assert!(error.contains("terminal_read"), "{error}");
}

fn staged(terminals: &Terminals, thread: &str) -> Arc<Execution> {
    let entry = terminals
        .stage(
            "",
            thread,
            std::path::PathBuf::from("/unused"),
            &serde_json::json!({"command": "echo hi", "request_id": "r1"}),
        )
        .expect("stage");
    entry.state().watch.requested = true;
    entry
}

fn end(entry: &Execution) -> bool {
    let mut state = entry.state();
    state.info.status = "completed".into();
    state.info.exit_code = Some(0);
    state.watch.exit()
}

#[test]
fn take_watch_exit_suppresses_when_already_read_or_reader_waiting() {
    let terminals = test_terminals("", &["t", "t2", "t3"]);
    let entry = staged(&terminals, "t");
    entry.state().watch.saw_end();
    assert!(!end(&entry));
    assert_eq!(entry.take_watch_exit(), None);

    let entry = staged(&terminals, "t2");
    entry.state().watch.readers = 1;
    assert!(!end(&entry));
    assert_eq!(entry.take_watch_exit(), None);

    let entry = staged(&terminals, "t3");
    assert!(end(&entry));
    let exit = entry.take_watch_exit().expect("watch exit");
    assert_eq!(exit.exit_code, Some(0));
    assert_eq!(exit.status, "completed");
    // Second call returns None (at most one notice per command).
    assert_eq!(entry.take_watch_exit(), None);
}

#[tokio::test]
async fn a_dropped_reader_hands_back_a_notice_held_back_at_exit() {
    let terminals = test_terminals("", &["t", "t2", "t3"]);
    let (sent, mut heard) = tokio::sync::mpsc::unbounded_channel();
    terminals.on_exit(Arc::new(move |entry: Arc<Execution>| {
        let _ = sent.send(entry.take_watch_exit());
    }));
    let entry = staged(&terminals, "t");

    // A read waits, the command exits, then the read is cancelled before it saw the end.
    let mut reader = ReaderGuard::new(entry.clone());
    reader.arm(&mut entry.state());
    assert!(!end(&entry), "a waiting reader holds the notice back");
    drop(reader);
    let exit = heard.recv().await.expect("callback ran").expect("notice claimed");
    assert_eq!(exit.exit_code, Some(0));

    // A reader that saw the end hands back nothing.
    let entry = staged(&terminals, "t2");
    let mut reader = ReaderGuard::new(entry.clone());
    reader.arm(&mut entry.state());
    assert!(!end(&entry));
    entry.state().watch.saw_end();
    drop(reader);
    tokio::task::yield_now().await;
    assert!(heard.try_recv().is_err());

    // A reader dropped while the command still runs hands back nothing: the exit sends it.
    let entry = staged(&terminals, "t3");
    let mut reader = ReaderGuard::new(entry.clone());
    reader.arm(&mut entry.state());
    drop(reader);
    tokio::task::yield_now().await;
    assert!(heard.try_recv().is_err());
    assert!(end(&entry));
}

#[test]
fn closing_a_session_cancels_its_notices_and_forgets_its_budget() {
    let terminals = test_terminals("", &["t"]);
    let entry = staged(&terminals, "t");
    terminals.watch_budget(|budget| budget.try_take("t", WatchNoticeLimit::default()));
    terminals.close_thread("t");
    assert!(!end(&entry), "a deleted session's command sends no notice");
    assert_eq!(entry.take_watch_exit(), None);
    assert!(!terminals.watch_budget(|budget| budget.tracks("t")));
}

/// Whether a notice can still wake session `thread` in the default budget.
fn pending(terminals: &Terminals, thread: &str) -> bool {
    terminals
        .pending_watch("", thread, WatchNoticeLimit::default())
        .is_some()
}

#[test]
fn a_notice_in_flight_is_pending_though_its_slot_is_taken() {
    let terminals = test_terminals("", &["t"]);
    let entry = staged(&terminals, "t");
    entry.state().info.status = "running".into();
    let one = WatchNoticeLimit::try_from(Some(1)).expect("valid cap");
    assert!(end(&entry));
    // The delivery takes the last slot, and its turn does not exist yet.
    assert!(entry.take_watch_exit().is_some());
    terminals.watch_budget(|budget| budget.try_take("t", one));
    assert!(terminals.pending_watch("", "t", one).is_some());
    entry.state().watch.delivered();
    assert!(terminals.pending_watch("", "t", one).is_none());
}

#[test]
fn a_command_kept_running_is_not_waited_for_but_a_staged_one_is_named() {
    let terminals = test_terminals("", &["kept", "staged"]);
    let kept = staged(&terminals, "kept");
    kept.state().info.status = "running".into();
    kept.state().keep_running = true;
    assert!(!pending(&terminals, "kept"), "a server the person needs is not a wake");
    assert!(end(&kept), "its exit still sends the notice");
    assert!(pending(&terminals, "kept"));

    let staged_one = staged(&terminals, "staged");
    let held = terminals.pending_watch("", "staged", WatchNoticeLimit::default());
    assert_eq!(held.as_deref(), Some("echo hi (awaiting approval)"));
    staged_one.state().info.status = "running".into();
    let held = terminals.pending_watch("", "staged", WatchNoticeLimit::default());
    assert_eq!(held.as_deref(), Some("echo hi"));
}

#[test]
fn the_session_waits_on_its_most_recently_started_watch() {
    let terminals = test_terminals("", &["t"]);
    let start = |name: &str, started_at: i64| {
        let entry = terminals
            .stage(
                "",
                "t",
                std::path::PathBuf::from("/unused"),
                &serde_json::json!({"command": "echo hi", "request_id": name}),
            )
            .expect("stage");
        let mut state = entry.state();
        state.watch.requested = true;
        state.info.name = name.into();
        state.info.status = "running".into();
        state.info.started_at = Some(started_at);
        drop(state);
        entry
    };
    let old = start("old build", 1_000);
    let new = start("new build", 2_000);
    assert_eq!(pending_name(&terminals), Some("new build".into()));

    // An older command staged after the newer one started still loses to it.
    let late = start("late stage", 500);
    assert_eq!(pending_name(&terminals), Some("new build".into()));

    // Once the newest is read, the next most recent is what the session waits on.
    new.state().watch.saw_end();
    assert_eq!(pending_name(&terminals), Some("old build".into()));
    old.state().watch.saw_end();
    assert_eq!(pending_name(&terminals), Some("late stage".into()));
    late.state().watch.saw_end();
    assert_eq!(pending_name(&terminals), None);
}

fn pending_name(terminals: &Terminals) -> Option<String> {
    terminals.pending_watch("", "t", WatchNoticeLimit::default())
}

#[test]
fn a_notice_is_pending_from_the_run_until_it_is_sent_or_can_not_come() {
    let terminals = test_terminals("", &["t"]);
    let entry = staged(&terminals, "t");
    entry.state().info.status = "running".into();
    assert!(pending(&terminals, "t"));
    assert!(!pending(&terminals, "other"));

    // Exited: due, so it is on its way until the delivery ends.
    assert!(end(&entry));
    assert!(pending(&terminals, "t"));
    assert!(entry.take_watch_exit().is_some());
    assert!(pending(&terminals, "t"), "claimed, not yet sent");
    entry.state().watch.delivered();
    assert!(!pending(&terminals, "t"));
}

#[test]
fn no_notice_is_pending_when_none_can_come() {
    let terminals = test_terminals("", &["read", "waiting", "declined", "denied", "plain", "closed"]);
    // The agent read the end, or a read waits on it.
    let read = staged(&terminals, "read");
    read.state().info.status = "running".into();
    assert!(pending(&terminals, "read"));
    read.state().watch.saw_end();
    assert!(!pending(&terminals, "read"));
    let waiting = staged(&terminals, "waiting");
    waiting.state().watch.readers = 1;
    waiting.state().info.status = "running".into();
    assert!(!end(&waiting));
    assert!(!pending(&terminals, "waiting"));
    // The person declined it, or Plan mode denied it: it never exits.
    for status in ["declined", "denied"] {
        let entry = staged(&terminals, status);
        entry.state().info.status = status.into();
        assert!(!pending(&terminals, status), "{status}");
    }
    // Not a watched command.
    let plain = staged(&terminals, "plain");
    plain.state().info.status = "running".into();
    plain.state().watch.requested = false;
    assert!(!pending(&terminals, "plain"));
    // The session is deleted.
    let closed = staged(&terminals, "closed");
    closed.state().info.status = "running".into();
    terminals.close_thread("closed");
    assert!(!pending(&terminals, "closed"));
}

#[test]
fn no_notice_is_pending_once_the_session_budget_is_spent() {
    let terminals = test_terminals("", &["t"]);
    let entry = staged(&terminals, "t");
    entry.state().info.status = "running".into();
    let one = WatchNoticeLimit::try_from(Some(1)).expect("valid cap");
    assert!(terminals.pending_watch("", "t", one).is_some());
    terminals.watch_budget(|budget| budget.try_take("t", one));
    assert!(terminals.pending_watch("", "t", one).is_none());
    assert!(terminals.pending_watch("", "t", WatchNoticeLimit::UNLIMITED).is_some());
    // The person's message gives the budget back.
    terminals.reset_watch_budget("t");
    assert!(terminals.pending_watch("", "t", one).is_some());
}

#[test]
fn a_notice_reads_back_as_the_command_and_how_it_ended() {
    let cases = [
        (
            exit("cd /tmp && (bash restack.sh", "completed", Some(0)),
            WatchEnd::Exited(0),
        ),
        (exit("cargo test", "failed", Some(101)), WatchEnd::Exited(101)),
        (exit("npm run dev", "interrupted", Some(1)), WatchEnd::Stopped),
        (exit("make", "failed", None), WatchEnd::NoCode),
        (exit("", "completed", Some(0)), WatchEnd::Exited(0)),
        (exit("echo \"hi\" (x) ) y", "completed", Some(2)), WatchEnd::Exited(2)),
        (exit(&"a".repeat(200), "completed", Some(0)), WatchEnd::Exited(0)),
    ];
    for (exit, end) in cases {
        for (text, delivered) in [(format_notice(&exit), true), (undelivered_notice(&exit), false)] {
            let read = watch_notice(&text).unwrap_or_else(|| panic!("reads {text}"));
            assert_eq!(
                read,
                WatchNotice {
                    id: exit.id.clone(),
                    name: exit.name.clone(),
                    end,
                    delivered
                },
                "{text}"
            );
        }
    }
}

#[test]
fn other_notices_are_not_read_as_a_watched_command() {
    for text in [
        "",
        "Compacted the conversation.",
        BUDGET_SPENT,
        "The watched command cmd-1 exited with code x. Read its output with terminal_read.",
        "The watched command cmd-1 exited with code 0.",
        "The watched command \"open (cmd-1) exited with code 0. Read its output with terminal_read.",
    ] {
        assert_eq!(watch_notice(text), None, "{text}");
    }
}
