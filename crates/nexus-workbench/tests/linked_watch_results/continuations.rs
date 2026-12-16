use super::*;
use nexus_workbench::Workbench;
use nexus_workbench::linked::results::RESULTS_HEADER;

async fn idle_lead(s: &Setup) -> ThreadSummary {
    root(
        s,
        NewThread {
            permission_mode: PermissionMode::BypassPermissions,
            ..new_root(&s.project, "Lead")
        },
    )
    .await
}

fn batches(wb: &Workbench, lead: &str) -> Vec<String> {
    users(&wb.events(lead, 0).expect("lead events"))
        .into_iter()
        .map(|(text, _)| text)
        .filter(|text| text.starts_with(RESULTS_HEADER))
        .collect()
}

async fn watch_exit(s: &Setup, child: &str, request: &str, turn: usize) -> String {
    let gate = s.root.join(request);
    let command = watched_gate(s, child, request, &gate).await;
    open(&gate);
    wait_for(&s.workbench, child, |events| watch_notices(events).len() == turn).await;
    command
}

async fn steered_watches(name: &str, brief: &str, count: usize) {
    let s = linked_setup(name);
    let lead = idle_lead(&s).await;
    let child = start(&s, &lead.id, SessionAgent::Claude, "Runner", brief).await;
    wait_for(&s.workbench, &child.id, |events| !texts(events).is_empty()).await;

    let mut commands = Vec::new();
    for index in 0..count {
        commands.push(watch_exit(&s, &child.id, &format!("watch-{index}"), index + 1).await);
    }

    for index in 0..count {
        wait_for(&s.workbench, &child.id, |events| turn_ends(events).len() == index + 1).await;
        let listed = s.workbench.list_children(&lead.id).expect("list children");
        let status = listed
            .sessions
            .iter()
            .find(|row| row.session_id == child.id)
            .expect("child");
        assert!(!status.has_result, "{status:?}");
        assert!(batches(&s.workbench, &lead.id).is_empty());
        if index == 0 {
            let error = s.workbench.compact(&child.id, None).await.expect_err("hold compaction");
            assert!(error.contains("queued work"), "{error}");
        }
        open(&s.root.join("memory").join(format!("watch-answer-{index}")));
    }

    wait_for(&s.workbench, &lead.id, |events| turn_ends(events).len() == 2).await;
    let end = last_end(&s, &child.id);
    let result = batches(&s.workbench, &lead.id);
    let [batch] = result.as_slice() else {
        panic!("expected one batch: {result:?}");
    };
    assert!(batch.contains(&format!("seq=\"{end}\"")), "{batch}");
    let mut previous = batch.find("Message 1 of this session.").expect("first answer");
    for command in commands {
        let answer = batch.find(&command).expect("watch answer");
        assert!(previous < answer, "{batch}");
        previous = answer;
    }
    let events = s.workbench.events(&child.id, 0).expect("child events");
    assert_eq!(
        events
            .iter()
            .filter(|row| { serde_json::to_value(&row.event).expect("event JSON")["kind"] == "watchTurn" })
            .count(),
        count,
        "each follow-up records its watch origin",
    );
    cross::done(s).await;
}

#[tokio::test]
async fn a_steered_watch_holds_the_first_answer_until_its_own_turn_ends() {
    steered_watches("steered-watch", "slow nostep watch-probe", 1).await;
}

#[tokio::test]
async fn two_steered_watches_hold_all_three_answers() {
    steered_watches(
        "steered-watch-pair",
        "slow nostep watch-probe watch-pair echo-after-open",
        2,
    )
    .await;
}

#[tokio::test]
async fn an_echo_in_the_open_turn_releases_the_hold() {
    let s = linked_setup("watch-echo");
    let lead = idle_lead(&s).await;
    let child = start(&s, &lead.id, SessionAgent::Claude, "Runner", "slow mid-turn").await;
    wait_for(&s.workbench, &child.id, |events| !texts(events).is_empty()).await;

    let command = watch_exit(&s, &child.id, "watch-echo", 1).await;
    wait_for(&s.workbench, &lead.id, |events| turn_ends(events).len() == 2).await;
    let result = batches(&s.workbench, &lead.id);
    assert_eq!(result.len(), 1, "{result:?}");
    assert!(result[0].contains("Heard mid-turn:"), "{result:?}");
    assert!(result[0].contains(&command), "{result:?}");
    assert_eq!(
        turn_end_seqs(&s.workbench.events(&child.id, 0).expect("events")).len(),
        1
    );
    watch_exit(&s, &child.id, "after-echo", 2).await;
    confirm_result(&s, &lead.id, &child.id, 3).await;
    cross::done(s).await;
}

async fn confirm_result(s: &Setup, lead: &str, child: &str, finishes: usize) {
    wait_for(&s.workbench, lead, |events| turn_ends(events).len() == finishes).await;
    until("parent read the result", || !has_result(&s.workbench, lead, child)).await;
}

#[tokio::test]
async fn a_parent_message_and_a_later_watch_each_send_their_own_result() {
    let s = linked_setup("watch-after-delivery");
    let lead = idle_lead(&s).await;
    let child = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Build")).await;
    confirm_result(&s, &lead.id, &child.id, 2).await;

    s.workbench
        .message_session(&lead.id, &child.id, "Check the build again")
        .await
        .expect("parent asks");
    confirm_result(&s, &lead.id, &child.id, 3).await;
    let parent_end = last_end(&s, &child.id);
    let result = batches(&s.workbench, &lead.id);
    assert_eq!(result.len(), 2, "{result:?}");
    assert!(result[1].contains(&format!("seq=\"{parent_end}\"")), "{result:?}");
    assert!(
        result[1].contains(">Message 2 of this session.</nexus-session-result>"),
        "{result:?}"
    );

    watch_exit(&s, &child.id, "watch-result", 1).await;
    confirm_result(&s, &lead.id, &child.id, 4).await;
    let watch_end = last_end(&s, &child.id);
    let result = batches(&s.workbench, &lead.id);
    assert_eq!(result.len(), 3, "{result:?}");
    assert!(watch_end > parent_end);
    assert!(result[2].contains(&format!("seq=\"{watch_end}\"")), "{result:?}");
    assert!(
        result[2].contains(">Message 3 of this session.</nexus-session-result>"),
        "{result:?}"
    );
    watch_exit(&s, &child.id, "another-watch-result", 2).await;
    confirm_result(&s, &lead.id, &child.id, 5).await;
    let result = batches(&s.workbench, &lead.id);
    assert_eq!(result.len(), 4, "{result:?}");
    assert!(
        result[3].contains(">Message 4 of this session.</nexus-session-result>"),
        "{result:?}"
    );
    cross::done(s).await;
}

#[tokio::test]
async fn compaction_a_scheduled_wake_and_a_person_turn_break_the_watch_chain() {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Barrier {
        Compaction,
        Wake,
        Person,
    }
    for barrier in [Barrier::Compaction, Barrier::Wake, Barrier::Person] {
        let s = setup_with(&format!("watch-barrier-{barrier:?}"), bounded(), true, |mut config| {
            config.terminal = true;
            config.wake_timing.delays.0 = Duration::ZERO;
            config
        });
        let lead = idle_lead(&s).await;
        s.host
            .extra
            .lock()
            .expect("fake environment")
            .insert("FAKE_CLAUDE_WAKE_SECONDS".into(), "0".into());
        let first_prompt = if barrier == Barrier::Wake {
            "wakeup autoturn"
        } else {
            "Build"
        };
        let child = finished_child(&s, &lead.id, child(SessionAgent::Claude, first_prompt)).await;
        confirm_result(&s, &lead.id, &child.id, 2).await;
        watch_exit(&s, &child.id, "before-barrier", 1).await;
        confirm_result(&s, &lead.id, &child.id, 3).await;

        match barrier {
            Barrier::Compaction => s.workbench.compact(&child.id, None).await.expect("compact"),
            Barrier::Person => s.workbench.send(&child.id, "Direct question").await.expect("send"),
            Barrier::Wake => {
                let store = nexus_workbench::store::Store::open(&s.root.join("workbench.sqlite3")).expect("store");
                let native = store.thread(&child.id).expect("read child").expect("child").native_id;
                let wake = thread(&s.workbench, &child.id).wake.expect("scheduled wake");
                until("wake is due", || nexus_workbench::now_ms() >= wake.at).await;
                open(&s.root.join("memory").join(format!("automatic-{native}")));
                open(&s.root.join("memory").join(format!("finish-automatic-{native}")));
            }
        }
        wait_for(&s.workbench, &child.id, |events| turn_ends(events).len() == 3).await;
        assert!(!has_result(&s.workbench, &lead.id, &child.id), "{barrier:?}");
        watch_exit(&s, &child.id, "after-barrier", 2).await;
        wait_for(&s.workbench, &child.id, |events| turn_ends(events).len() == 4).await;

        s.workbench.reap_idle();
        assert!(!has_result(&s.workbench, &lead.id, &child.id), "{barrier:?}");
        assert_eq!(batches(&s.workbench, &lead.id).len(), 2, "{barrier:?}");
        cross::done(s).await;
    }
}

#[tokio::test]
async fn reopening_resumes_an_armed_parent_for_a_second_watch_result() {
    let s = setup_with("watch-reopen", bounded(), true, |config| Config {
        terminal: true,
        idle_after: Duration::from_millis(100),
        ..config
    });
    let lead = idle_lead(&s).await;
    let child = finished_child(
        &s,
        &lead.id,
        StartChild {
            title: Some("Runner".into()),
            ..child(SessionAgent::Claude, "Build wakeup")
        },
    )
    .await;
    confirm_result(&s, &lead.id, &child.id, 2).await;
    let gate = gate(&s);
    watched_gate(&s, &child.id, "watch-reopen", &gate).await;
    until("parent is reaped", || {
        s.workbench.reap_idle();
        !s.workbench.is_live(&lead.id)
    })
    .await;
    assert!(s.workbench.is_live(&child.id));
    let prior_end = last_end(&s, &lead.id);
    s.host
        .extra
        .lock()
        .expect("fake environment")
        .insert("FAKE_CLAUDE_INIT_ONLY".into(), "1".into());

    open(&gate);
    wait_for(&s.workbench, &child.id, |events| turn_ends(events).len() == 2).await;
    assert!(has_result(&s.workbench, &lead.id, &child.id));
    wait_for(&s.workbench, &lead.id, |events| {
        events.iter().any(|row| {
            row.seq > prior_end
                && matches!(&row.event, WbEvent::Connection { connection } if connection.native_id.is_some())
        })
    })
    .await;
    s.workbench.shutdown().await;
    s.host
        .extra
        .lock()
        .expect("fake environment")
        .remove("FAKE_CLAUDE_INIT_ONLY");

    let reopened = reopen(&s, bounded());
    reopened.reap_idle();
    wait_for(&reopened, &lead.id, |events| turn_ends(events).len() == 4).await;
    let result = batches(&reopened, &lead.id);
    assert!(
        result
            .last()
            .expect("resumed batch")
            .contains("Message 2 of this session."),
        "{result:?}"
    );
    until("reopened parent read the result", || {
        !has_result(&reopened, &lead.id, &child.id)
    })
    .await;
    reopened.shutdown().await;
    cross::done(s).await;
}

#[derive(Clone, Copy, Debug)]
enum UnreadFollowUp {
    Subagent,
    Leftover,
    OtherNotice,
    Person,
}

async fn unread_parent_result(follow_up: UnreadFollowUp) {
    let s = linked_setup(&format!("unread-{follow_up:?}"));
    let lead = idle_lead(&s).await;
    let child = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Build")).await;
    confirm_result(&s, &lead.id, &child.id, 2).await;
    s.workbench
        .send(&lead.id, "slow Lead is busy")
        .await
        .expect("busy parent");
    let prompt = match follow_up {
        UnreadFollowUp::Subagent => "bgagent Survey it",
        UnreadFollowUp::Leftover => "relay Build again",
        UnreadFollowUp::OtherNotice => "slow nostep watch-probe Build again",
        UnreadFollowUp::Person => "Build again",
    };
    s.workbench
        .message_session(&lead.id, &child.id, prompt)
        .await
        .expect("parent asks");

    let mut leftover = None;
    match follow_up {
        UnreadFollowUp::Subagent => {
            wait_for(&s.workbench, &child.id, |events| turn_ends(events).len() == 2).await;
            trigger(&s, "bgagent-end");
            wait_for(&s.workbench, &child.id, |events| {
                events.iter().any(|event| {
                    matches!(&event.event, WbEvent::Task {status, ..}
                    if *status != nexus_workbench::event::TaskStatus::Running)
                })
            })
            .await;
            trigger(&s, "bgagent-turn");
        }
        UnreadFollowUp::Leftover => {
            wait_for(&s.workbench, &child.id, |events| {
                events
                    .iter()
                    .filter(|row| matches!(&row.event, WbEvent::TurnStart { .. }))
                    .count()
                    == 2
            })
            .await;
            let gate = gate(&s);
            let started = s
                .workbench
                .terminal(
                    &child.id,
                    "run",
                    json!({
                        "command": format!("printf 'probe-ready\n'; {}", gated(&gate, "exit 0")),
                        "request_id": "leftover",
                    }),
                    false,
                )
                .await
                .expect("start leftover");
            let id = started["id"].as_str().expect("command id").to_owned();
            output_seen(&s.workbench, &child.id, &id, "probe-ready").await;
            leftover = Some((gate, id));
            end_relay(&s, &child.id).await;
        }
        UnreadFollowUp::OtherNotice => {
            wait_for(&s.workbench, &child.id, |events| {
                texts(events).iter().any(|text| text == "Message 2 of this session.")
            })
            .await;
            s.workbench
                .steer_notice(&child.id, "App action is ready.")
                .expect("steer the notice");
            wait_for(&s.workbench, &child.id, |events| turn_ends(events).len() == 2).await;
            assert!(!has_result(&s.workbench, &lead.id, &child.id));
            open(&s.root.join("memory").join("watch-answer-0"));
        }
        UnreadFollowUp::Person => {
            wait_for(&s.workbench, &child.id, |events| turn_ends(events).len() == 2).await;
            s.workbench
                .send(&child.id, "Direct question")
                .await
                .expect("person asks");
        }
    }

    let events = wait_for(&s.workbench, &child.id, |events| turn_ends(events).len() == 3).await;
    let latest = turn_end_seqs(&events)[2];
    assert_eq!(batches(&s.workbench, &lead.id).len(), 1);
    let answer = wait_on(&s, &lead.id, &child.id, Duration::from_secs(2)).await;
    let [result] = answer.results.as_slice() else {
        panic!("{answer:?}")
    };
    assert_eq!(result.seq, latest);
    assert!(result.last_message.contains("Message 2 of this session."), "{result:?}");
    let last = match follow_up {
        UnreadFollowUp::Subagent => "The survey is in.",
        UnreadFollowUp::OtherNotice => "Heard next turn: App action is ready.",
        UnreadFollowUp::Leftover | UnreadFollowUp::Person => "Message 3 of this session.",
    };
    assert!(result.last_message.contains(last), "{result:?}");
    if let Some((gate, id)) = leftover {
        open(&gate);
        wait_command_ended(&s.workbench, &child.id, &id).await;
    }
    cross::done(s).await;
}

#[tokio::test]
async fn an_unread_parent_result_includes_the_subagent_follow_up() {
    unread_parent_result(UnreadFollowUp::Subagent).await;
}

#[tokio::test]
async fn an_unread_parent_result_includes_the_leftover_command_reminder() {
    unread_parent_result(UnreadFollowUp::Leftover).await;
}

#[tokio::test]
async fn an_unread_parent_result_includes_a_steered_non_watch_notice() {
    unread_parent_result(UnreadFollowUp::OtherNotice).await;
}

#[tokio::test]
async fn an_unread_parent_result_survives_a_person_turn() {
    unread_parent_result(UnreadFollowUp::Person).await;
}

#[tokio::test]
async fn one_claude_follow_up_can_answer_two_watch_notices() {
    let s = linked_setup("watch-combine");
    let lead = idle_lead(&s).await;
    let child = start(
        &s,
        &lead.id,
        SessionAgent::Claude,
        "Runner",
        "slow nostep watch-probe watch-pair watch-combine",
    )
    .await;
    wait_for(&s.workbench, &child.id, |events| !texts(events).is_empty()).await;
    let first = watch_exit(&s, &child.id, "first-combined", 1).await;
    let second = watch_exit(&s, &child.id, "second-combined", 2).await;
    wait_for(&s.workbench, &child.id, |events| turn_ends(events).len() == 1).await;
    assert!(batches(&s.workbench, &lead.id).is_empty());
    open(&s.root.join("memory").join("watch-answer-0"));
    confirm_result(&s, &lead.id, &child.id, 2).await;
    let results = batches(&s.workbench, &lead.id);
    let [result] = results.as_slice() else {
        panic!("{results:?}");
    };
    assert!(result.contains("Message 1 of this session."), "{result}");
    assert!(result.contains(&first) && result.contains(&second), "{result}");
    let events = s.workbench.events(&child.id, 0).expect("child events");
    assert_eq!(turn_end_seqs(&events).len(), 2);
    cross::done(s).await;
}

#[tokio::test]
async fn an_unread_watch_result_survives_a_later_person_turn() {
    let s = linked_setup("watch-before-person");
    let lead = idle_lead(&s).await;
    let child = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Build")).await;
    confirm_result(&s, &lead.id, &child.id, 2).await;
    s.workbench
        .send(&lead.id, "slow Lead is busy")
        .await
        .expect("busy parent");
    watch_exit(&s, &child.id, "watch-result-unread", 1).await;
    let events = wait_for(&s.workbench, &child.id, |events| turn_ends(events).len() == 2).await;
    let watch_end = turn_end_seqs(&events)[1];
    until("watch result is pending", || {
        has_result(&s.workbench, &lead.id, &child.id)
    })
    .await;

    s.workbench
        .send(&child.id, "Direct question")
        .await
        .expect("person asks");
    wait_for(&s.workbench, &child.id, |events| turn_ends(events).len() == 3).await;
    assert_eq!(batches(&s.workbench, &lead.id).len(), 1);
    let answer = wait_on(&s, &lead.id, &child.id, Duration::from_secs(2)).await;
    let [result] = answer.results.as_slice() else {
        panic!("{answer:?}");
    };
    assert_eq!(result.seq, watch_end);
    assert_eq!(result.last_message, "Message 2 of this session.");
    cross::done(s).await;
}

#[tokio::test]
async fn a_peer_inbox_message_waits_while_claude_replays_the_watch() {
    let s = linked_setup("watch-before-peer");
    let lead = idle_lead(&s).await;
    let peer = idle_lead(&s).await;
    let child = start(&s, &lead.id, SessionAgent::Claude, "Runner", "slow nostep watch-probe").await;
    wait_for(&s.workbench, &child.id, |events| !texts(events).is_empty()).await;
    let peer_message = "A question from a peer";
    s.workbench
        .message_session(&peer.id, &child.id, peer_message)
        .await
        .expect("peer sends");
    let watch = watch_exit(&s, &child.id, "watch-result-before-peer", 1).await;
    wait_for(&s.workbench, &child.id, |events| turn_ends(events).len() == 1).await;
    let events = s.workbench.events(&child.id, 0).expect("child events");
    assert!(!users(&events).iter().any(|(text, _)| text.contains(peer_message)));
    assert!(batches(&s.workbench, &lead.id).is_empty());
    open(&s.root.join("memory").join("watch-answer-0"));
    confirm_result(&s, &lead.id, &child.id, 2).await;
    let events = answered(&s.workbench, &child.id, peer_message).await;
    let peer_seq = events
        .iter()
        .find_map(|row| match &row.event {
            WbEvent::User { text, .. } if text.contains(peer_message) => Some(row.seq),
            _ => None,
        })
        .expect("peer message");
    assert!(peer_seq > turn_end_seqs(&events)[1]);
    let results = batches(&s.workbench, &lead.id);
    assert!(results.iter().any(|batch| batch.contains(&watch)), "{results:?}");
    cross::done(s).await;
}

#[tokio::test]
async fn a_person_prompt_and_slash_command_wait_for_the_watch_follow_up() {
    let s = linked_setup("watch-before-person-queue");
    let lead = idle_lead(&s).await;
    let child = start(
        &s,
        &lead.id,
        SessionAgent::Claude,
        "Runner",
        "slow nostep watch-probe echo-after-open",
    )
    .await;
    wait_for(&s.workbench, &child.id, |events| !texts(events).is_empty()).await;
    let watch = watch_exit(&s, &child.id, "watch-before-person-input", 1).await;
    wait_for(&s.workbench, &child.id, |events| turn_ends(events).len() == 1).await;
    s.workbench
        .send(&child.id, "Direct question")
        .await
        .expect("park the person's prompt");
    s.workbench
        .send(&child.id, "/review retained arguments")
        .await
        .expect("park the slash command");
    let events = s.workbench.events(&child.id, 0).expect("child events");
    assert_eq!(
        events
            .iter()
            .filter(|row| matches!(row.event, WbEvent::TurnStart { .. }))
            .count(),
        1
    );
    let queued: Vec<_> = events
        .iter()
        .filter_map(|row| match &row.event {
            WbEvent::QueueNoticeHold { seq, held: true } => Some(*seq),
            _ => None,
        })
        .collect();
    assert_eq!(queued.len(), 2);
    let delivery = |events: &[nexus_workbench::event::StoredEvent]| {
        let rows: Vec<_> = events.iter().map(|row| (row.seq, row.at, row.event.clone())).collect();
        nexus_workbench::queued_delivery::Queue::of(&rows)
    };
    assert_eq!(
        delivery(&events)
            .waiting
            .iter()
            .map(|(seq, _)| *seq)
            .collect::<Vec<_>>(),
        queued
    );
    open(&s.root.join("memory").join("watch-answer-0"));
    let events = wait_for(&s.workbench, &child.id, |events| turn_ends(events).len() == 4).await;
    let ends = turn_end_seqs(&events);
    let released: Vec<_> = events
        .iter()
        .filter_map(|row| match &row.event {
            WbEvent::QueueNoticeHold { seq, held: false } => Some((*seq, row.seq)),
            _ => None,
        })
        .collect();
    assert_eq!(released.iter().map(|(seq, _)| *seq).collect::<Vec<_>>(), queued);
    assert!(ends[1] < released[0].1 && ends[2] < released[1].1);
    assert!(texts(&events).iter().any(|text| text.contains(&watch)));
    assert!(delivery(&events).waiting.is_empty());
    cross::done(s).await;
}
