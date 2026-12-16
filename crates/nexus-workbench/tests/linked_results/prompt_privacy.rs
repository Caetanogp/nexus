//! Replay the child's stored queue events through the real wait and result reader.

use super::*;
use nexus_workbench::event::ThreadSummary;
use nexus_workbench::orchestra::tools::READ_SESSION_RESULT;

struct Fixture {
    setup: Setup,
    parent: ThreadSummary,
    child: ThreadSummary,
    store: Store,
}

impl Fixture {
    async fn new(name: &str) -> Self {
        let setup = setup(name, bounded());
        let parent = root_at_work(&setup, new_root(&setup.project, "relay Coordinate")).await;
        let child = start(&setup, &parent.id, SessionAgent::Claude, "Builder", "Begin").await;
        let first = answer(&setup, &parent.id, all(&[&child.id])).await;
        relay(&setup, &parent.id, &first.text()).await;
        until("first result confirmed", || {
            !has_result(&setup.workbench, &parent.id, &child.id)
        })
        .await;
        setup.workbench.restart(&child.id).expect("stop the child's fake");
        until_stopped(&setup.workbench, &child.id).await;
        let store = Store::open(&setup.root.join("workbench.sqlite3")).expect("store");
        Self {
            setup,
            parent,
            child,
            store,
        }
    }

    fn append(&self, event: WbEvent) -> i64 {
        self.store
            .append(&self.child.id, now_ms(), &event)
            .expect("child event")
            .seq
    }

    fn prompt(&self, sender: Option<Sender>) -> i64 {
        self.append(WbEvent::User {
            text: "Continue".into(),
            images: vec![],
            from: sender,
            inbox_ids: vec![],
        })
    }

    fn parent_prompt(&self) -> i64 {
        self.prompt(from(&self.parent.id, &self.parent.title))
    }

    fn begin(&self, turn_id: &str) {
        self.append(WbEvent::TurnStart {
            turn_id: turn_id.into(),
        });
    }

    fn end(&self, turn_id: &str, text: String) {
        self.append(WbEvent::Text {
            id: turn_id.into(),
            text,
            parent: None,
        });
        self.append(WbEvent::TurnEnd {
            turn_id: turn_id.into(),
            status: TurnStatus::Completed,
            cost_usd: None,
            duration_ms: 0,
            error: None,
            cursor: None,
        });
    }

    async fn result(&self, turn_id: &str, expected: &str, readable: bool) {
        self.end(turn_id, expected.into());
        let got = answer(&self.setup, &self.parent.id, all(&[&self.child.id])).await;
        let [result] = got.results.as_slice() else {
            panic!("one result expected: {got:?}")
        };
        assert_eq!(result.seq, last_end(&self.setup, &self.child.id));
        let page = self
            .setup
            .workbench
            .read_session_result(&self.parent.id, &self.child.id, result.seq, 0);
        if readable {
            assert!(
                result
                    .last_message
                    .contains(&format!("[Cut here: use {READ_SESSION_RESULT}"))
            );
            assert_eq!(page.expect("full answer").text, expected);
        } else {
            assert!(
                result
                    .last_message
                    .ends_with("[Cut here: the rest is in that session's log.]")
            );
            assert_eq!(page.expect_err("person input stays private").code, OrchCode::BadInput);
        }
        relay(&self.setup, &self.parent.id, &got.text()).await;
        until("result confirmed", || {
            !has_result(&self.setup.workbench, &self.parent.id, &self.child.id)
        })
        .await;
    }

    async fn finish(self) {
        self.setup.workbench.shutdown().await;
        let _ = std::fs::remove_dir_all(&self.setup.root);
    }
}

#[tokio::test]
async fn cancelled_person_prompts_preserve_parent_results() {
    for earlier in [false, true] {
        let fixture = Fixture::new(&format!("cancelled-person-{earlier}")).await;
        fixture.parent_prompt();
        let initial = if earlier { "held" } else { "answer" };
        fixture.begin(initial);
        let seq = fixture.prompt(None);
        fixture.append(WbEvent::QueueCancel { seq });
        if earlier {
            fixture.end(initial, "Holding for the follow-up.".into());
            fixture.begin("answer");
        }
        fixture.result("answer", &"&".repeat(2_000), true).await;
        fixture.finish().await;
    }
}

#[tokio::test]
async fn cancelling_an_edited_prompt_after_turn_end_releases_the_original_answer() {
    let fixture = Fixture::new("cancelled-person-after-end").await;
    fixture.parent_prompt();
    fixture.begin("answer");
    let seq = fixture.prompt(None);
    fixture.append(WbEvent::QueueEdit {
        seq,
        text: "Reworded prompt".into(),
    });
    let long = "&".repeat(2_000);
    fixture.result("answer", &long, false).await;
    let turn_end = last_end(&fixture.setup, &fixture.child.id);
    let read = || {
        fixture
            .setup
            .workbench
            .read_session_result(&fixture.parent.id, &fixture.child.id, turn_end, 0)
    };

    let cancellation = fixture.append(WbEvent::QueueCancel { seq });
    assert_eq!(read().expect("answer after queue cancellation").text, long);

    fixture.append(WbEvent::Rewind {
        before: cancellation,
        cursor: None,
    });
    assert_eq!(read().expect_err("rewound cancellation").code, OrchCode::BadInput);
    fixture.finish().await;
}

#[tokio::test]
async fn a_later_person_turn_leaves_the_original_parent_answer_readable() {
    let fixture = Fixture::new("person-prompt-in-later-turn").await;
    fixture.parent_prompt();
    fixture.begin("answer");
    let person = fixture.prompt(None);
    let long = "&".repeat(2_000);
    fixture.result("answer", &long, false).await;
    let original = last_end(&fixture.setup, &fixture.child.id);

    fixture.begin("person");
    fixture.append(WbEvent::Read { seq: person });
    let parent = fixture.parent_prompt();
    fixture.append(WbEvent::QueueSteer { seq: parent });
    fixture.result("person", &long, false).await;
    let read = || {
        fixture
            .setup
            .workbench
            .read_session_result(&fixture.parent.id, &fixture.child.id, original, 0)
    };
    assert_eq!(read().expect("original parent answer").text, long);

    // A provider can acknowledge a steer after the next TurnStart and Read.
    fixture.append(WbEvent::QueueSteer { seq: person });
    assert_eq!(read().expect_err("late steer").code, OrchCode::BadInput);
    fixture.finish().await;
}

#[tokio::test]
async fn a_new_run_drops_the_old_queue_before_its_parent_turn() {
    let fixture = Fixture::new("restart-with-old-person-queue").await;
    fixture.parent_prompt();
    fixture.begin("before-restart");
    fixture.prompt(None);
    fixture.end("before-restart", "Stopping before the queued prompt.".into());

    fixture.parent_prompt();
    fixture.begin("after-restart");
    fixture.append(WbEvent::Session {
        nexus_session_id: None,
        native_id: Some("new process".into()),
        model: None,
        via: fixture.child.via,
        resumed: true,
    });
    fixture.result("after-restart", &"&".repeat(2_000), true).await;
    fixture.finish().await;
}

#[tokio::test]
async fn an_autonomous_start_does_not_clear_a_queued_person_prompt() {
    let fixture = Fixture::new("queued-person-after-autonomous-start").await;
    fixture.parent_prompt();
    fixture.begin("parent");
    let person = fixture.prompt(None);
    fixture.append(WbEvent::QueueEdit {
        seq: person,
        text: "Queue parked for editing".into(),
    });
    fixture.end("parent", "Working.".into());
    fixture.begin("autonomous");
    fixture.end("autonomous", "Continuing.".into());

    fixture.begin("person");
    let parent = fixture.parent_prompt();
    fixture.append(WbEvent::QueueSteer { seq: parent });
    fixture.result("person", &"&".repeat(2_000), false).await;
    fixture.finish().await;
}

#[tokio::test]
async fn person_turn_without_read_stays_private_then_parent_can_read_its_own_result() {
    let fixture = Fixture::new("person-without-read").await;
    fixture.prompt(None);
    fixture.begin("answer");
    let seq = fixture.parent_prompt();
    fixture.append(WbEvent::QueueSteer { seq });
    let long = "&".repeat(2_000);
    fixture.result("answer", &long, false).await;
    fixture.parent_prompt();
    fixture.begin("follow-up");
    fixture.result("follow-up", &long, true).await;
    fixture.finish().await;
}

#[tokio::test]
async fn person_steer_without_read_stays_private() {
    let fixture = Fixture::new("person-steer-without-read").await;
    fixture.parent_prompt();
    fixture.begin("answer");
    let seq = fixture.prompt(None);
    fixture.append(WbEvent::QueueSteer { seq });
    let long = "&".repeat(2_000);
    fixture.result("answer", &long, false).await;
    fixture.append(WbEvent::Read { seq });
    fixture.parent_prompt();
    fixture.begin("late-read");
    fixture.result("late-read", &long, false).await;
    fixture.parent_prompt();
    fixture.begin("follow-up");
    fixture.result("follow-up", &long, true).await;
    fixture.finish().await;
}
