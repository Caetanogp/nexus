//! Real in-memory store, registered producers, handle/append and coherent read; no agent process/toolchain fixtures.
use super::Partial;
use crate::driver::{Out, Protocol, Say};
use crate::event::{SessionAgent, ThreadSummary, TurnStatus, Usage, WbEvent};
use crate::store::{Store, ThreadRecord};
use crate::{Config, Emit, Host, Launch, LaunchRequest, Live, ProcessEnd, Result, Workbench};
use futures::future::BoxFuture;
use serde_json::json;
use std::{
    path::Path,
    sync::{Arc, Mutex, OnceLock, TryLockError, Weak},
    time::Instant,
};
#[derive(Default)]
struct Owner {
    identity: Mutex<String>,
    ended: Mutex<Vec<String>>,
    emitted: Mutex<Vec<Emit>>,
    locked_delta_producer: OnceLock<Weak<Live>>,
}
impl Host for Owner {
    fn session_choice_identity(&self) -> Option<String> {
        Some(self.identity.lock().expect("fixture identity lock").clone())
    }
    fn launch(&self, _: LaunchRequest) -> BoxFuture<'static, Result<Launch>> {
        Box::pin(async { panic!("snapshot fixture never launches") })
    }
    fn ended(&self, id: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        self.ended.lock().expect("fixture ended-session lock").push(id);
        Box::pin(async { true })
    }
    fn price(&self, _: &str, _: &Usage) -> Option<f64> {
        None
    }
    fn emit(&self, emit: Emit) {
        if matches!(emit, Emit::Delta(_))
            && let Some(live) = self.locked_delta_producer.get().and_then(Weak::upgrade)
        {
            assert!(
                matches!(live.state.try_lock(), Err(TryLockError::WouldBlock)),
                "a timer delta must reach the host while the live state is locked"
            );
        }
        self.emitted.lock().expect("fixture emissions").push(emit);
    }
}
struct Silent;
impl Protocol for Silent {
    fn open(&mut self) -> Vec<Out> {
        vec![]
    }
    fn say_with_seq(&mut self, _: Say, _seq: Option<i64>) -> Vec<Out> {
        vec![]
    }
    fn read(&mut self, _: &str) -> Vec<Out> {
        vec![]
    }
}
fn producer() -> Arc<Live> {
    crate::test_live::test_live(Silent).0
}

fn fixture() -> (Workbench, Arc<Owner>, Arc<Live>) {
    fixture_for(SessionAgent::Claude)
}

fn fixture_for(agent: SessionAgent) -> (Workbench, Arc<Owner>, Arc<Live>) {
    let store = Store::in_memory().expect("in-memory fixture store");
    let project = store
        .add_project(Path::new("/fixture/snapshot"), 100)
        .expect("fixture project insertion");
    let summary:ThreadSummary=serde_json::from_value(json!({"id":"side","projectId":project.id,"title":"Side","agent":agent,"model":null,"permissionMode":"default","via":"nexus","status":"idle","costUsd":0.,"nexusSessions":[],"createdAt":100,"updatedAt":100,"archived":false,"sideChat":true,"sourceThreadId":"parent"})).expect("valid fixture thread summary");
    store
        .insert_thread(&ThreadRecord {
            summary,
            native_id: "native".into(),
            native_started: false,
            scope: "scope-a".into(),
            fork_from: None,
            seed: None,
            automatic_title: false,
            delivered_seq: 0,
            halt: None,
        })
        .expect("fixture thread insertion");
    let owner = Arc::new(Owner {
        identity: Mutex::new("person-a".into()),
        ..Owner::default()
    });
    let wb = Workbench::new(
        store,
        owner.clone(),
        Config {
            scope: "scope-a".into(),
            ..Config::default()
        },
    )
    .expect("fixture workbench initialization");
    let live = crate::test_live::test_live_for(agent, Silent).0;
    wb.inner
        .live
        .lock()
        .expect("fixture live-producer registry")
        .insert("side".into(), live.clone());
    (wb, owner, live)
}
fn text(id: &str) -> WbEvent {
    WbEvent::Text {
        id: id.into(),
        parent: None,
        text: "complete".into(),
    }
}

fn stream(wb: &Workbench, live: &Live, id: &str, parent: Option<&str>, text: &str) {
    wb.handle(
        "side",
        live,
        Out::Delta {
            id: id.into(),
            parent: parent.map(str::to_owned),
            text: text.into(),
        },
    )
    .expect("agent text delta");
}

fn codex_fixture() -> (
    Workbench,
    Arc<Owner>,
    Arc<Live>,
    tokio::sync::mpsc::UnboundedReceiver<crate::Input>,
) {
    let (wb, owner, _) = fixture_for(SessionAgent::Codex);
    let mut driver = crate::codex::Driver::new(&crate::driver::Start {
        mode: crate::event::PermissionMode::Default,
        model: None,
        effort: None,
        fast: false,
        native_id: "native",
        resume: false,
        fork: false,
        cwd: "/fixture",
        rewind: None,
        rewind_required: false,
        on_subscription: false,
        instructions: None,
        prompt: None,
        name: None,
    });
    driver.open();
    driver.read(r#"{"id":2,"result":{"thread":{"id":"native"}}}"#);
    driver.read(r#"{"method":"turn/started","params":{"threadId":"native","turn":{"id":"turn"}}}"#);
    let (live, input) = crate::test_live::test_live_for(SessionAgent::Codex, driver);
    wb.inner
        .live
        .lock()
        .expect("registry")
        .insert("side".into(), live.clone());
    (wb, owner, live, input)
}

fn native(method: &str, turn: &str, fields: serde_json::Value) -> String {
    let mut params = fields.as_object().expect("Codex notification fields").clone();
    params.insert("threadId".into(), json!("native"));
    params.insert("turnId".into(), json!(turn));
    json!({ "method": method, "params": params }).to_string()
}

fn read_native(wb: &Workbench, live: &Live, line: String) {
    wb.outs("side", live, live.read_output(Some(&line)))
        .expect("handle Codex notification");
}

const PERSON_RECEIPT_SEQ: i64 = 30;

fn same_text_receipt_fixture(notice_first: bool) -> (Workbench, Arc<Live>) {
    let (wb, _, live) = fixture();
    wb.begin_own_turn("side", &live).expect("active turn");
    let mut state = live.state();
    for seq in if notice_first {
        [None, Some(PERSON_RECEIPT_SEQ)]
    } else {
        [Some(PERSON_RECEIPT_SEQ), None]
    } {
        state.unreserved_steers.sent(seq, "same");
        match seq {
            Some(seq) => state.unread.push_back((seq, "same".into())),
            None => {
                state.steered_notices.push(
                    "same".into(),
                    crate::steered_notices::NoticeKind::Watch,
                    None,
                    Instant::now(),
                );
                state.steered_notices.sent("same");
            }
        }
    }
    drop(state);
    (wb, live)
}

fn person_receipts(wb: &Workbench) -> usize {
    wb.reader()
        .events_after("side", 0)
        .expect("transcript")
        .iter()
        .filter(|row| {
            matches!(
                row.event,
                WbEvent::Read {
                    seq: PERSON_RECEIPT_SEQ
                }
            )
        })
        .count()
}

#[tokio::test(start_paused = true)]
async fn a_person_receipt_cannot_acknowledge_a_notice_with_the_same_text() {
    for notice_first in [true, false] {
        let (wb, live) = same_text_receipt_fixture(notice_first);
        wb.handle(
            "side",
            &live,
            Out::Taken {
                texts: vec!["same".into()],
            },
        )
        .expect("ambiguous text receipt");
        assert_eq!(person_receipts(&wb), 1);
        let mut state = live.state();
        assert!(
            state.steered_notices.holds(),
            "the person's text must leave the watch notice pending"
        );
        state.unreserved_steers.ended_turn();
        assert!(state.unreserved_steers.crossed_result);
    }
}

#[tokio::test(start_paused = true)]
async fn a_distinct_notice_in_a_joined_text_receipt_still_confirms() {
    let (wb, live) = same_text_receipt_fixture(true);
    {
        let mut state = live.state();
        state.steered_notices.push(
            "different".into(),
            crate::steered_notices::NoticeKind::Watch,
            None,
            Instant::now(),
        );
        state.steered_notices.sent("different");
        state.unreserved_steers.sent(None, "different");
    }
    wb.handle(
        "side",
        &live,
        Out::Taken {
            texts: vec!["different".into(), "same".into()],
        },
    )
    .expect("joined text receipt");
    assert_eq!(person_receipts(&wb), 1);
    let state = live.state();
    assert!(state.steered_notices.holds());
    assert_eq!(state.unreserved_steers.notices, ["same"]);
}

#[tokio::test(start_paused = true)]
async fn exact_notice_then_person_receipts_with_the_same_text_stay_separate() {
    use crate::driver::InputOrigin;
    let (wb, live) = same_text_receipt_fixture(false);
    wb.handle(
        "side",
        &live,
        Out::InputConfirmed {
            origins: vec![InputOrigin::Notice("same".into())],
        },
    )
    .expect("exact notice receipt");
    assert!(!live.state().steered_notices.holds());
    assert_eq!(person_receipts(&wb), 0);
    assert_eq!(live.state().unread.len(), 1);
    wb.handle(
        "side",
        &live,
        Out::InputConfirmed {
            origins: vec![InputOrigin::Message(PERSON_RECEIPT_SEQ)],
        },
    )
    .expect("exact person receipt");
    assert_eq!(person_receipts(&wb), 1);
    let mut state = live.state();
    state.unreserved_steers.ended_turn();
    assert!(!state.unreserved_steers.crossed_result);
}

#[tokio::test(start_paused = true)]
async fn exact_mixed_receipts_with_the_same_text_settle_both_inputs() {
    use crate::driver::InputOrigin;
    for notice_first in [true, false] {
        let (wb, live) = same_text_receipt_fixture(notice_first);
        let mut origins = vec![
            InputOrigin::Message(PERSON_RECEIPT_SEQ),
            InputOrigin::Notice("same".into()),
        ];
        if notice_first {
            origins.reverse();
        }
        wb.handle("side", &live, Out::InputConfirmed { origins })
            .expect("exact mixed receipt");
        assert_eq!(person_receipts(&wb), 1);
        let mut state = live.state();
        assert!(!state.steered_notices.holds());
        state.unreserved_steers.ended_turn();
        assert!(!state.unreserved_steers.crossed_result);
    }
}

fn native_delta(id: &str, text: &str) -> String {
    native("item/agentMessage/delta", "turn", json!({"itemId": id, "delta": text}))
}

fn native_start(id: &str) -> String {
    native(
        "item/started",
        "turn",
        json!({"item": {"type":"agentMessage", "id":id}}),
    )
}

fn native_text(id: &str, text: &str) -> String {
    native(
        "item/completed",
        "turn",
        json!({"item": {"type":"agentMessage", "id":id, "text":text}}),
    )
}

fn native_echo(item: &str, turn: &str, client_id: Option<&str>, texts: &[&str]) -> String {
    let content: Vec<_> = texts.iter().map(|text| json!({"type":"text", "text":text})).collect();
    native(
        "item/completed",
        turn,
        json!({"item": {"type":"userMessage", "id":item, "clientId": client_id, "content":content}}),
    )
}

fn sent_steer(input: &mut tokio::sync::mpsc::UnboundedReceiver<crate::Input>) -> (u64, String) {
    while let Ok(crate::Input::Line(line)) = input.try_recv() {
        let request: serde_json::Value = serde_json::from_str(&line).expect("app-server request");
        if request["method"] == "turn/steer" {
            return (
                request["id"].as_u64().expect("request ID"),
                request["params"]["clientUserMessageId"]
                    .as_str()
                    .expect("steer client ID")
                    .to_owned(),
            );
        }
    }
    panic!("the driver sent a steer");
}

async fn queue_follow_up(wb: &Workbench, text: &str) -> i64 {
    wb.send_logged(
        "side",
        text,
        vec![],
        None,
        true,
        crate::SendContext {
            queued: true,
            ..Default::default()
        },
    )
    .await
    .expect("queue follow-up")
    .expect("queued row")
}

#[tokio::test(start_paused = true)]
async fn codex_steering_withdraws_held_text_before_the_turn_ends() {
    let (wb, owner, live, mut input) = codex_fixture();
    read_native(&wb, &live, native_delta("first", "Some unfinished text"));
    let seq = queue_follow_up(&wb, "Follow up").await;
    wb.queue_steer("side", seq).expect("send queued follow-up");
    let (_, client_id) = sent_steer(&mut input);

    read_native(&wb, &live, native_text("first", "The earlier item completed"));
    read_native(&wb, &live, native_start("abandoned"));
    read_native(&wb, &live, native_delta("abandoned", "Starts after send"));
    stream(&wb, &live, "abandoned", Some("task"), "Child's text");
    read_native(
        &wb,
        &live,
        native_echo("steer", "turn", Some(&client_id), &["Follow up"]),
    );
    read_native(&wb, &live, native_text("answer", "The next item completed"));
    wb.flush_due_replies("side", &live, Instant::now() + crate::reply_stream::IDLE_FLUSH);

    let emitted = owner.emitted.lock().expect("fixture emissions");
    let drafts: Vec<_> = emitted
        .iter()
        .filter_map(|emit| match emit {
            Emit::Delta(delta) => Some((delta.id.as_str(), delta.parent.as_deref(), delta.text.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(drafts, [("abandoned", Some("task"), "Child's text")]);
    drop(emitted);

    let snapshot = wb.thread_stream("side", 0).expect("snapshot before result");
    assert_eq!(snapshot.messages.len(), 1);
    assert_eq!(snapshot.messages[0].parent.as_deref(), Some("task"));
    assert!(
        snapshot
            .events
            .iter()
            .any(|stored| matches!(stored.event, WbEvent::Read { seq: read } if read == seq))
    );
    assert!(
        snapshot
            .events
            .iter()
            .any(|stored| matches!(&stored.event, WbEvent::Text { id, .. } if id == "answer"))
    );
}

#[tokio::test(start_paused = true)]
async fn a_notice_retires_decoded_drafts_and_delayed_echoes_preserve_new_replies() {
    let (wb, owner, live, mut input) = codex_fixture();
    read_native(&wb, &live, native_delta("old", "Visible lead"));
    stream(&wb, &live, "old", Some("task"), "Visible child");
    let due = || Instant::now() + crate::reply_stream::IDLE_FLUSH;
    wb.flush_due_replies("side", &live, due());

    let line = native_delta("decoded", "Decoded before the Workbench handles it");
    let decoded = live.read_output(Some(&line));
    wb.steer_notice("side", "Command finished")
        .expect("send notice during decode/handle gap");
    let (_, client_id) = sent_steer(&mut input);
    wb.outs("side", &live, decoded).expect("publish the decoded delta");

    read_native(
        &wb,
        &live,
        native_echo("unrelated", "turn", None, &["Command finished"]),
    );
    read_native(
        &wb,
        &live,
        native_echo("mismatched", "old-turn", Some(&client_id), &["Command finished"]),
    );
    assert_eq!(
        wb.thread_stream("side", 0)
            .expect("snapshot before confirmation")
            .messages
            .len(),
        3
    );

    read_native(
        &wb,
        &live,
        native_echo("notice", "turn", Some(&client_id), &["Command finished", "Second part"]),
    );
    read_native(&wb, &live, native_start("new"));
    read_native(&wb, &live, native_delta("new", "Genuine continuation"));
    read_native(
        &wb,
        &live,
        native_echo("notice", "turn", Some(&client_id), &["Command finished"]),
    );
    read_native(&wb, &live, native_delta("old", "late tail"));
    read_native(&wb, &live, native_delta("decoded", "late tail"));
    stream(&wb, &live, "old", Some("task"), "Visible child and suffix");

    wb.events("side", 0).expect("reconnect transcript read");
    wb.flush_due_replies("side", &live, due());
    wb.flush_due_replies("side", &live, due() + crate::reply_stream::IDLE_FLUSH);

    let snapshot = wb.thread_stream("side", 0).expect("snapshot after reconnect");
    assert_eq!(snapshot.messages.len(), 2);
    assert!(snapshot.messages.iter().any(|m| m.id == "new" && m.parent.is_none()));
    assert!(
        snapshot
            .messages
            .iter()
            .any(|m| m.id == "old" && m.parent.as_deref() == Some("task"))
    );
    let visible = owner.emitted.lock().expect("fixture emissions");
    let old_output: Vec<_> = visible
        .iter()
        .filter_map(|emit| match emit {
            Emit::Delta(delta) if delta.id == "old" && delta.parent.is_none() => Some(delta.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(old_output, ["Visible lead", ""]);
    assert!(
        visible.iter().any(
            |emit| matches!(emit, Emit::Delta(delta) if delta.id == "new" && delta.text == "Genuine continuation")
        )
    );
    drop(visible);

    read_native(&wb, &live, native_text("old", "Authoritative late final"));
    assert!(wb.reader().events_after("side", 0).expect("durable events").iter().any(
        |stored| matches!(&stored.event, WbEvent::Text { id, text, .. } if id == "old" && text == "Authoritative late final")
    ));

    let retry = crate::test_live::test_live_for(SessionAgent::Codex, Silent).0;
    wb.inner
        .live
        .lock()
        .expect("registry")
        .insert("side".into(), retry.clone());
    stream(&wb, &retry, "old", None, "Fresh producer");
    assert_eq!(
        wb.thread_stream("side", 0).expect("fresh snapshot").messages[0].text,
        "Fresh producer"
    );
}

#[tokio::test(start_paused = true)]
async fn a_refused_denial_reason_cannot_withdraw_a_draft() {
    let (wb, _owner, live, mut input) = codex_fixture();
    read_native(&wb, &live, native_delta("lead", "Still working"));
    let deny = || Say::Deny {
        request_id: "approval".into(),
        message: Some("Keep the current version".into()),
    };

    live.tell(deny());
    let (request, refused) = sent_steer(&mut input);
    read_native(
        &wb,
        &live,
        json!({"id":request,"error":{"code":-32600,"message":"refused"}}).to_string(),
    );
    read_native(
        &wb,
        &live,
        native_echo("late", "turn", Some(&refused), &["Keep the current version"]),
    );
    assert_eq!(
        wb.thread_stream("side", 0).expect("after refusal").messages[0].id,
        "lead"
    );

    live.tell(deny());
    let (_, accepted) = sent_steer(&mut input);
    read_native(
        &wb,
        &live,
        native_echo("accepted", "turn", Some(&accepted), &["Keep the current version"]),
    );
    assert!(
        wb.thread_stream("side", 0)
            .expect("after acceptance")
            .messages
            .is_empty()
    );
}

#[tokio::test(start_paused = true)]
async fn a_cut_stream_withdraws_only_unfinished_items_replaced_by_the_retry() {
    let (wb, owner, live, _) = codex_fixture();
    let busy = || {
        native(
            "error",
            "turn",
            json!({
                "willRetry":true, "error":{"codexErrorInfo":"serverOverloaded"}
            }),
        )
    };
    let cut = || {
        native(
            "error",
            "turn",
            json!({
                "willRetry":true, "error":{"codexErrorInfo":{"responseStreamDisconnected":{"httpStatusCode":null}}}
            }),
        )
    };
    read_native(&wb, &live, native_delta("resumes", "A"));
    read_native(&wb, &live, busy());
    read_native(&wb, &live, native_delta("replaced", "B"));
    wb.flush_due_replies("side", &live, Instant::now() + crate::reply_stream::IDLE_FLUSH);
    assert_eq!(
        wb.thread_stream("side", 0)
            .expect("after transient error")
            .messages
            .len(),
        2
    );

    read_native(&wb, &live, cut());
    assert_eq!(wb.thread_stream("side", 0).expect("before retry").messages.len(), 2);
    read_native(&wb, &live, native_delta("resumes", " continues"));
    read_native(&wb, &live, native_start("replacement"));
    read_native(&wb, &live, native_delta("replacement", "C"));
    read_native(&wb, &live, native_delta("replaced", " late"));
    let snapshot = wb.thread_stream("side", 0).expect("after retry");
    assert_eq!(
        snapshot.messages.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
        ["A continues", "C"]
    );
    read_native(&wb, &live, cut());
    read_native(
        &wb,
        &live,
        native(
            "item/started",
            "turn",
            json!({
                "item": {"type":"commandExecution", "id":"tool-only", "command":"pwd", "status":"inProgress"}
            }),
        ),
    );
    assert!(
        wb.thread_stream("side", 0)
            .expect("retry starts a tool without text")
            .messages
            .is_empty()
    );
    let visible = owner.emitted.lock().expect("fixture emissions");
    assert!(
        visible
            .iter()
            .any(|emit| matches!(emit, Emit::Delta(delta) if delta.id == "replaced"
        && matches!(delta.update(), crate::event::DeltaUpdate::Withdraw(_))))
    );
}

#[tokio::test(start_paused = true)]
async fn duplicate_tool_starts_do_not_replace_a_continuing_reply_after_a_cut() {
    for completed in [false, true] {
        let (wb, owner, live, _) = codex_fixture();
        let command = |method: &str, id: &str| {
            native(
                method,
                "turn",
                json!({"item":{
                    "type":"commandExecution","id":id,"command":"pwd","status":"inProgress"
                }}),
            )
        };
        let cut = || {
            native(
                "error",
                "turn",
                json!({
                    "willRetry":true,
                    "error":{"codexErrorInfo":{"responseStreamDisconnected":{"httpStatusCode":null}}}
                }),
            )
        };
        read_native(&wb, &live, command("item/started", "tool"));
        if completed {
            read_native(&wb, &live, command("item/completed", "tool"));
        }
        read_native(&wb, &live, native_start("reply"));
        read_native(&wb, &live, native_delta("reply", "Before"));
        let due = Instant::now() + crate::reply_stream::IDLE_FLUSH;
        wb.flush_due_replies("side", &live, due);
        read_native(&wb, &live, cut());
        read_native(&wb, &live, command("item/started", "tool"));
        read_native(&wb, &live, native_delta("reply", " and after"));
        wb.flush_due_replies("side", &live, Instant::now() + crate::reply_stream::IDLE_FLUSH);
        let partial = wb.thread_stream("side", 0).expect("continued reply").messages;
        assert_eq!(
            partial.iter().map(|message| message.text.as_str()).collect::<Vec<_>>(),
            ["Before and after"],
            "duplicate tool after completion={completed}"
        );
        assert!(
            owner
                .emitted
                .lock()
                .expect("live pushes")
                .iter()
                .all(|emit| { !matches!(emit, Emit::Delta(delta) if delta.id == "reply" && delta.text.is_empty()) })
        );

        assert!(owner.emitted.lock().expect("continuation pushes").iter().any(|emit| {
            matches!(emit, Emit::Delta(delta) if delta.id == "reply" &&
                (delta.text == "Before and after" || (delta.text == " and after" && delta.offset == Some(6))))
        }));

        read_native(&wb, &live, cut());
        read_native(&wb, &live, command("item/started", "new-tool"));
        assert!(
            wb.thread_stream("side", 0)
                .expect("fresh replacement")
                .messages
                .is_empty()
        );
        assert!(
            owner
                .emitted
                .lock()
                .expect("live pushes")
                .iter()
                .any(|emit| { matches!(emit, Emit::Delta(delta) if delta.id == "reply" && delta.text.is_empty()) })
        );
    }
}

#[tokio::test(start_paused = true)]
async fn the_next_named_turn_can_stream_with_an_omitted_item_start() {
    let (wb, _, live, _) = codex_fixture();
    read_native(&wb, &live, native_delta("old", "First turn"));
    read_native(&wb, &live, native_text("old", "First final"));
    read_native(
        &wb,
        &live,
        native(
            "turn/completed",
            "turn",
            json!({
                "turn":{"id":"turn","status":"completed"}
            }),
        ),
    );
    read_native(
        &wb,
        &live,
        native("turn/started", "next", json!({"turn":{"id":"next"}})),
    );
    read_native(&wb, &live, native_delta("old", "Late prior turn delta"));
    read_native(
        &wb,
        &live,
        native(
            "item/agentMessage/delta",
            "next",
            json!({
                "itemId":"new","delta":"No start"
            }),
        ),
    );
    let snapshot = wb.thread_stream("side", 0).expect("later partial");
    assert_eq!(
        snapshot.messages.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
        ["No start"]
    );

    read_native(
        &wb,
        &live,
        native(
            "item/completed",
            "next",
            json!({
                "item":{"type":"agentMessage","id":"new","text":"Final"}
            }),
        ),
    );
    read_native(
        &wb,
        &live,
        native(
            "item/agentMessage/delta",
            "next",
            json!({
                "itemId":"new","delta":"Late current turn delta"
            }),
        ),
    );
    read_native(
        &wb,
        &live,
        json!({"method":"item/started","params":{
            "threadId":"native","item":{"type":"agentMessage","id":"unscoped"}
        }})
        .to_string(),
    );
    assert!(
        wb.thread_stream("side", 0)
            .expect("without verified text")
            .messages
            .is_empty()
    );
    read_native(
        &wb,
        &live,
        native(
            "item/agentMessage/delta",
            "next",
            json!({
                "itemId":"unscoped","delta":"Tagged delta after an unscoped start"
            }),
        ),
    );
    let snapshot = wb.thread_stream("side", 0).expect("confirmed new start");
    assert_eq!(
        snapshot.messages.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
        ["Tagged delta after an unscoped start"]
    );
}

#[tokio::test(start_paused = true)]
async fn a_retry_replay_of_a_finished_start_keeps_the_continuing_reply() {
    let (wb, owner, live, _) = codex_fixture();
    read_native(&wb, &live, native_start("finished"));
    read_native(&wb, &live, native_delta("finished", "Earlier"));
    read_native(&wb, &live, native_text("finished", "Earlier final"));
    read_native(&wb, &live, native_start("continuing"));
    read_native(&wb, &live, native_delta("continuing", "First"));
    wb.flush_due_replies("side", &live, Instant::now() + crate::reply_stream::IDLE_FLUSH);
    read_native(
        &wb,
        &live,
        native(
            "error",
            "turn",
            json!({
                "willRetry":true, "error":{"codexErrorInfo":{"responseStreamDisconnected":{"httpStatusCode":null}}}
            }),
        ),
    );
    read_native(&wb, &live, native_start("finished"));
    read_native(&wb, &live, native_delta("continuing", " and second"));
    let snapshot = wb.thread_stream("side", 0).expect("continuing retry");
    assert_eq!(snapshot.messages[0].text, "First and second");
    assert!(
        owner
            .emitted
            .lock()
            .expect("fixture pushes")
            .iter()
            .all(|emit| { !matches!(emit, Emit::Delta(delta) if delta.id == "continuing" && delta.text.is_empty()) })
    );
}

#[test]
fn an_interrupted_child_cannot_reopen_old_text_after_the_ledger_fills() {
    let (wb, _, live, _) = codex_fixture();
    for n in 0..4097 {
        wb.append_from("side", &live, text(&format!("prior-{n}")))
            .expect("prior final");
    }
    read_native(
        &wb,
        &live,
        native(
            "item/started",
            "turn",
            json!({
                "item":{"type":"subAgentActivity","id":"call","kind":"started","agentThreadId":"child","agentPath":"/root/child"}
            }),
        ),
    );
    let child = |method: &str, fields: serde_json::Value| {
        let mut params = fields;
        params["threadId"] = json!("child");
        read_native(&wb, &live, json!({"method":method,"params":params}).to_string());
    };
    let begin = |turn: &str| child("turn/started", json!({"turn":{"id":turn}}));
    let end = |turn: &str| child("turn/completed", json!({"turn":{"id":turn,"status":"interrupted"}}));
    let open = |turn: &str, id: &str| {
        child(
            "item/started",
            json!({
                "turnId":turn,"item":{"type":"agentMessage","id":id}
            }),
        )
    };
    let delta = |turn: &str, id: &str, text: &str| {
        child(
            "item/agentMessage/delta",
            json!({
                "turnId":turn,"itemId":id,"delta":text
            }),
        )
    };
    let messages = || {
        let after = wb.store().last_event_seq("side").expect("tail cursor");
        wb.thread_stream("side", after).expect("child snapshot").messages
    };

    begin("A");
    open("A", "old");
    delta("A", "old", "Original draft");
    assert_eq!(messages()[0].text, "Original draft");
    end("A");
    open("A", "old");
    delta("A", "old", "Late text");
    assert!(messages().is_empty());
    begin("B");
    open("B", "new");
    delta("B", "new", "Successor");
    begin("C");
    open("C", "current");
    delta("C", "current", "Successor");
    begin("A");
    end("B");
    delta("B", "new", "Stale successor");
    end("A");
    open("A", "old");
    delta("A", "old", "Even later");
    delta("C", "current", " continues");
    assert_eq!(
        messages()
            .iter()
            .map(|message| message.text.as_str())
            .collect::<Vec<_>>(),
        ["Successor continues"]
    );
}

#[test]
fn parent_task_completion_cannot_end_a_named_successor() {
    let (wb, _, live, _) = codex_fixture();
    read_native(
        &wb,
        &live,
        native(
            "item/started",
            "turn",
            json!({
                "item":{"type":"subAgentActivity","id":"call","kind":"started","agentThreadId":"child","agentPath":"/root/child"}
            }),
        ),
    );
    let child = |method: &str, mut params: serde_json::Value| {
        params["threadId"] = json!("child");
        read_native(&wb, &live, json!({"method":method,"params":params}).to_string());
    };
    child("turn/started", json!({"turn":{"id":"A"}}));
    child("turn/completed", json!({"turn":{"id":"A","status":"completed"}}));
    child("turn/started", json!({"turn":{"id":"B"}}));
    child(
        "item/started",
        json!({"turnId":"B","item":{"type":"agentMessage","id":"current"}}),
    );
    child(
        "item/agentMessage/delta",
        json!({"turnId":"B","itemId":"current","delta":"Before"}),
    );
    read_native(
        &wb,
        &live,
        native(
            "item/completed",
            "turn",
            json!({
                "item":{"type":"subAgentActivity","id":"late-report","kind":"completed","agentThreadId":"child"}
            }),
        ),
    );
    read_native(
        &wb,
        &live,
        native(
            "item/completed",
            "turn",
            json!({
                "item":{"type":"collabAgentToolCall","tool":"wait","id":"late-wait","agentsStates":{"child":{"status":"completed"}}}
            }),
        ),
    );
    child(
        "item/agentMessage/delta",
        json!({"turnId":"B","itemId":"current","delta":" and after"}),
    );
    let snapshot = wb.thread_stream("side", 0).expect("child still active");
    assert_eq!(
        snapshot
            .messages
            .iter()
            .map(|message| message.text.as_str())
            .collect::<Vec<_>>(),
        ["Before and after"]
    );
}

#[tokio::test(start_paused = true)]
async fn a_childs_first_scoped_item_makes_it_stoppable_on_a_spend_trip() {
    for delta_first in [false, true] {
        let (wb, _, live, mut input) = codex_fixture();
        wb.begin_own_turn("side", &live).expect("lead turn");
        {
            let mut state = live.state();
            state.turns.front_mut().expect("lead turn").person = true;
            state.spawned = true;
            state.capabilities = Some(crate::event::AgentCapabilities {
                stop: vec!["agent".into()],
                ..Default::default()
            });
        }
        let mut descendant = wb.reader().thread("side").expect("stored session").expect("session");
        descendant.summary.id = "descendant".into();
        descendant.summary.parent_thread_id = Some("side".into());
        wb.store().insert_thread(&descendant).expect("spend tree descendant");
        wb.inner.config.lock().expect("config").orchestration.crew_spend_usd = Some(1.0);
        read_native(
            &wb,
            &live,
            native(
                "item/started",
                "turn",
                json!({
                    "item":{"type":"subAgentActivity","id":"call","kind":"started","agentThreadId":"child","agentPath":"/root/child"}
                }),
            ),
        );
        assert!(live.state().book.running_agents(true).is_empty());
        wb.count_call("side", &live, "fixture-model", &Usage::default());
        assert!(wb.tripped("side"));
        let child = |method: &str, mut params: serde_json::Value| {
            params["threadId"] = json!("child");
            read_native(&wb, &live, json!({"method":method,"params":params}).to_string());
        };
        if delta_first {
            child(
                "item/agentMessage/delta",
                json!({"turnId":"A","itemId":"answer","delta":"Child"}),
            );
        } else {
            child(
                "item/started",
                json!({"turnId":"A","item":{"type":"agentMessage","id":"answer"}}),
            );
        }
        assert_eq!(
            live.state().book.running_agents(true),
            ["child"],
            "delta-first: {delta_first}"
        );
        let request = tokio::time::timeout(std::time::Duration::from_secs(1), input.recv())
            .await
            .expect("spend trip requested a stop")
            .expect("stop input");
        let crate::Input::Line(request) = request else {
            panic!("expected native stop request")
        };
        let request: serde_json::Value = serde_json::from_str(&request).expect("native request");
        assert_eq!(request["method"], "turn/interrupt");
        assert_eq!(request["params"], json!({"threadId":"child","turnId":"A"}));
        assert!(live.state().turns.front().is_some_and(|turn| turn.person));

        read_native(&wb, &live, json!({"id":request["id"],"result":{}}).to_string());
        tokio::task::yield_now().await;
        for _ in 0..2 {
            child("turn/started", json!({"turn":{"id":"A"}}));
        }
        child(
            "item/agentMessage/delta",
            json!({"turnId":"old","itemId":"stale","delta":"stale"}),
        );
        tokio::task::yield_now().await;
        assert!(
            input.try_recv().is_err(),
            "delayed start or stale item must not stop the task again"
        );
    }
}

fn child_without_first_start(scoped_item: bool, reported_end: bool) {
    let (wb, _, live, _) = codex_fixture();
    read_native(
        &wb,
        &live,
        native(
            "item/started",
            "turn",
            json!({
                "item":{"type":"subAgentActivity","id":"call","kind":"started","agentThreadId":"child","agentPath":"/root/child"}
            }),
        ),
    );
    let child = |method: &str, mut params: serde_json::Value| {
        params["threadId"] = json!("child");
        read_native(&wb, &live, json!({"method":method,"params":params}).to_string());
    };
    let parent_end = || {
        read_native(
            &wb,
            &live,
            native(
                "item/completed",
                "turn",
                json!({
                    "item":{"type":"subAgentActivity","id":"report-A","kind":"completed","agentThreadId":"child"}
                }),
            ),
        )
    };
    if scoped_item {
        child(
            "item/agentMessage/delta",
            json!({"turnId":"A","itemId":"old","delta":"From A"}),
        );
    }
    if reported_end {
        parent_end();
    }
    child("turn/started", json!({"turn":{"id":"B"}}));
    child(
        "item/agentMessage/delta",
        json!({"turnId":"B","itemId":"new","delta":"From B"}),
    );
    if reported_end && !scoped_item {
        child(
            "item/completed",
            json!({"item":{"type":"agentMessage","id":"old-unscoped","text":"Ambiguous answer"}}),
        );
        assert!(
            !wb.reader()
                .events_after("side", 0)
                .expect("child events")
                .iter()
                .any(|row| matches!(&row.event, WbEvent::Text { id, .. } if id == "old-unscoped"))
        );
    }
    parent_end();
    child("turn/completed", json!({"turn":{"id":"A","status":"completed"}}));
    child(
        "item/agentMessage/delta",
        json!({"turnId":"B","itemId":"new","delta":" still running"}),
    );
    assert_eq!(
        wb.thread_stream("side", 0)
            .expect("current child")
            .messages
            .iter()
            .map(|message| message.text.as_str())
            .collect::<Vec<_>>(),
        ["From B still running"]
    );
}

#[test]
fn a_child_with_a_missing_first_start_retires_its_draft_when_replaced() {
    child_without_first_start(true, false);
}

#[test]
fn a_duplicate_parent_report_after_a_missing_first_start_cannot_end_the_successor() {
    child_without_first_start(true, true);
    child_without_first_start(false, true);
}

#[test]
fn a_scoped_child_final_after_parent_completion_still_reaches_the_log() {
    late_child_final_after_parent(true, false, 0);
}

#[test]
fn a_first_child_final_can_follow_a_parent_only_end() {
    late_child_final_after_parent(false, false, 0);
}

#[test]
fn an_unscoped_first_final_can_follow_an_unnamed_parent_end() {
    late_child_final_after_parent(false, true, 0);
}

#[test]
fn an_additional_late_child_final_survives_an_overflowing_terminal_ledger() {
    late_child_final_after_parent(true, false, 4097);
}

fn late_child_final_after_parent(named: bool, unscoped: bool, prior: usize) {
    let (wb, _, live, _) = codex_fixture();
    read_native(
        &wb,
        &live,
        native(
            "item/started",
            "turn",
            json!({
                "item":{"type":"subAgentActivity","id":"call","kind":"started","agentThreadId":"child","agentPath":"/root/child"}
            }),
        ),
    );
    let child = |method: &str, mut params: serde_json::Value| {
        params["threadId"] = json!("child");
        read_native(&wb, &live, json!({"method":method,"params":params}).to_string());
    };
    if named {
        child("turn/started", json!({"turn":{"id":"A"}}));
        child(
            "item/agentMessage/delta",
            json!({"turnId":"A","itemId":"answer","delta":"Draft"}),
        );
    }
    for n in 0..prior {
        child(
            "item/completed",
            json!({"turnId":"A","item":{
                "type":"agentMessage","id":format!("commentary-{n}"),"text":"Earlier commentary"
            }}),
        );
    }
    read_native(
        &wb,
        &live,
        native(
            "item/completed",
            "turn",
            json!({
                "item":{"type":"subAgentActivity","id":"report","kind":"completed","agentThreadId":"child"}
            }),
        ),
    );
    child(
        "item/agentMessage/delta",
        json!({"turnId":"A","itemId":"answer","delta":"Late tail"}),
    );
    let late_final = |id: &str, turn: Option<&str>| {
        let mut params = json!({"item":{"type":"agentMessage","id":id,"text":"Durable child answer"}});
        if let Some(turn) = turn {
            params["turnId"] = json!(turn);
        }
        child("item/completed", params);
    };
    let scope = (!unscoped).then_some("A");
    if prior > 0 {
        wb.append_from("side", &live, text("answer"))
            .expect("same ID on the lead is unrelated");
        late_final("commentary-4096", scope);
    }
    late_final("answer", scope);
    late_final("answer", scope);
    if unscoped {
        late_final("answer", Some("A"));
    }
    let rows = wb.reader().events_after("side", 0).expect("durable child events");
    assert_eq!(
        rows.iter()
            .filter(|row| matches!(
                &row.event, WbEvent::Text { id, parent: Some(parent), .. } if id == "answer" && parent == "call"
            ))
            .count(),
        1
    );
    if prior > 0 {
        assert_eq!(
            rows.iter()
                .filter(|row| matches!(
                    &row.event, WbEvent::Text { id, .. } if id == "commentary-4096"
                ))
                .count(),
            1
        );
    }
    let through = rows.last().expect("durable tail").seq;
    assert!(
        wb.thread_stream("side", through)
            .expect("finalized child")
            .messages
            .is_empty()
    );
    child("turn/started", json!({"turn":{"id":"A"}}));
    assert!(
        wb.thread_stream("side", through)
            .expect("closed child")
            .messages
            .is_empty()
    );

    child("turn/started", json!({"turn":{"id":"B"}}));
    child(
        "item/agentMessage/delta",
        json!({"turnId":"B","itemId":"successor","delta":"Fresh child"}),
    );
    late_final("unrelated-old", Some("A"));
    // A parent-only shutdown names the child thread, so it cannot retire a named successor.
    read_native(
        &wb,
        &live,
        native(
            "item/completed",
            "turn",
            json!({
                "item":{"type":"collabAgentToolCall","tool":"wait","id":"old-wait",
                    "agentsStates":{"child":{"status":"shutdown"}}}
            }),
        ),
    );
    let snapshot = wb.thread_stream("side", through).expect("successor");
    assert!(snapshot.messages.iter().any(|draft| draft.id == "successor"));
    assert!(
        !snapshot
            .events
            .iter()
            .any(|row| matches!(&row.event, WbEvent::Text { id, .. } if id == "unrelated-old"))
    );
}

fn mixed_child_envelopes<'a>(wb: &'a Workbench, live: &'a Live) -> impl Fn(&str, serde_json::Value) + use<'a> {
    read_native(
        wb,
        live,
        native(
            "item/started",
            "turn",
            json!({
                "item":{"type":"subAgentActivity","id":"call","kind":"started","agentThreadId":"child","agentPath":"/root/child"}
            }),
        ),
    );
    move |method, mut params| {
        params["threadId"] = json!("child");
        read_native(wb, live, json!({"method":method,"params":params}).to_string());
    }
}

fn end_mixed_child_from_parent(wb: &Workbench, live: &Live) {
    read_native(
        wb,
        live,
        native(
            "item/completed",
            "turn",
            json!({
                "item":{"type":"subAgentActivity","id":"report","kind":"completed","agentThreadId":"child"}
            }),
        ),
    );
}

fn child_final_envelope(id: &str, turn: Option<&str>) -> serde_json::Value {
    let mut params = json!({"item":{"type":"agentMessage","id":id,"text":"Durable child answer"}});
    if let Some(turn) = turn {
        params["turnId"] = json!(turn);
    }
    params
}

fn child_text_count(wb: &Workbench, id: &str) -> usize {
    wb.reader()
        .events_after("side", 0)
        .expect("child transcript")
        .iter()
        .filter(|row| {
            matches!(
                &row.event, WbEvent::Text { id: found, parent: Some(call), .. } if found == id && call == "call"
            )
        })
        .count()
}

fn replay_after_naming_unnamed_child(prior: usize) {
    let (wb, _, live, _) = codex_fixture();
    let child = mixed_child_envelopes(&wb, &live);
    for n in 0..prior {
        child("item/completed", child_final_envelope(&format!("commentary-{n}"), None));
    }
    child("item/completed", child_final_envelope("answer", None));
    child(
        "item/agentMessage/delta",
        json!({"turnId":"A","itemId":"another","delta":"Names this turn"}),
    );
    end_mixed_child_from_parent(&wb, &live);
    child("item/completed", child_final_envelope("answer", Some("A")));
    assert_eq!(child_text_count(&wb, "answer"), 1);
}

#[test]
fn naming_an_unnamed_child_preserves_its_final_identity() {
    replay_after_naming_unnamed_child(0);
}

#[test]
fn naming_an_unnamed_child_preserves_its_final_identity_after_overflow() {
    replay_after_naming_unnamed_child(4097);
}

fn unscoped_final_after_named_closure(name_before_close: bool) {
    let (wb, _, live, _) = codex_fixture();
    let child = mixed_child_envelopes(&wb, &live);
    if name_before_close {
        child("turn/started", json!({"turn":{"id":"A"}}));
    }
    end_mixed_child_from_parent(&wb, &live);
    if !name_before_close {
        child("item/completed", child_final_envelope("commentary", Some("A")));
    }
    child("item/completed", child_final_envelope("answer", None));
    assert_eq!(child_text_count(&wb, "answer"), 1);
    child("item/completed", child_final_envelope("answer", Some("A")));
    child("item/completed", child_final_envelope("answer", None));
    child("turn/started", json!({"turn":{"id":"B"}}));
    child("item/completed", child_final_envelope("stale", None));
    child("item/completed", child_final_envelope("stale", Some("A")));
    child("item/completed", child_final_envelope("successor", Some("B")));
    assert_eq!(child_text_count(&wb, "answer"), 1);
    assert_eq!(child_text_count(&wb, "stale"), 0);
    assert_eq!(child_text_count(&wb, "successor"), 1);
}

#[test]
fn a_named_parent_closed_child_accepts_an_unscoped_final() {
    unscoped_final_after_named_closure(true);
}

#[test]
fn a_child_named_by_late_commentary_accepts_an_unscoped_final() {
    unscoped_final_after_named_closure(false);
}

fn provisional_child_summary(fresh_answer: Option<&str>) {
    let (wb, _, live, _) = codex_fixture();
    let child = mixed_child_envelopes(&wb, &live);
    read_native(
        &wb,
        &live,
        native(
            "item/completed",
            "turn",
            json!({
                "item":{"type":"collabAgentToolCall","tool":"wait","id":"report-A",
                    "agentsStates":{"child":{"status":"completed","message":"Parent report from A"}}}
            }),
        ),
    );
    let mut old = child_final_envelope("old-answer", None);
    old["item"]["text"] = json!("Answer from A");
    child("item/completed", old.clone());
    let closed = wb.store().last_event_seq("side").expect("closed A");
    let earlier = wb.reader().events_after("side", 0).expect("first transcript");
    assert!(earlier.iter().any(|row| matches!(
        &row.event, WbEvent::Task { task_id, status: crate::event::TaskStatus::Completed, description, .. }
            if task_id == "child" && description == "Parent report from A"
    )));
    assert!(earlier.iter().any(|row| matches!(
        &row.event, WbEvent::ToolResult { id, output, .. } if id == "call" && output == "Parent report from A"
    )));

    child("turn/started", json!({"turn":{"id":"B"}}));
    if let Some(fresh_answer) = fresh_answer {
        let mut fresh = child_final_envelope("fresh-answer", Some("B"));
        fresh["item"]["text"] = json!(fresh_answer);
        child("item/completed", fresh);
    }
    // The old item can be replayed in the candidate turn's envelope.
    old["turnId"] = json!("B");
    child("item/completed", old);
    child("turn/completed", json!({"turn":{"id":"B","status":"completed"}}));
    assert_eq!(child_text_count(&wb, "old-answer"), 1);
    assert_eq!(
        child_text_count(&wb, "fresh-answer"),
        usize::from(fresh_answer.is_some())
    );

    let later = wb.reader().events_after("side", closed).expect("successor transcript");
    let descriptions: Vec<_> = later
        .iter()
        .filter_map(|row| match &row.event {
            WbEvent::Task {
                task_id,
                status: crate::event::TaskStatus::Completed,
                description,
                ..
            } if task_id == "child" => Some(description.as_str()),
            _ => None,
        })
        .collect();
    let results: Vec<_> = later
        .iter()
        .filter_map(|row| match &row.event {
            WbEvent::ToolResult { id, output, .. } if id == "call" => Some(output.as_str()),
            _ => None,
        })
        .collect();
    let expected = [fresh_answer.unwrap_or_default()];
    assert_eq!((descriptions, results), (expected.to_vec(), expected.to_vec()));
}

#[test]
fn a_provisional_child_summary_uses_its_unique_final_even_if_old_text_replays_afterward() {
    provisional_child_summary(Some("Fresh answer from B"));
}

#[test]
fn a_provisional_child_summary_stays_empty_when_only_old_text_replays() {
    provisional_child_summary(None);
}

#[derive(Clone, Copy)]
enum PriorChildCompletion {
    BeforeAnswer,
    AfterAnswer,
    WithoutAnswer,
    AfterSuccessorStart,
    AfterSuccessorStartWithoutAnswer,
    Missing,
}

async fn child_successor_remains_stoppable(prior: PriorChildCompletion) {
    let (wb, _, live, mut input) = codex_fixture();
    wb.begin_own_turn("side", &live).expect("lead turn");
    {
        let mut state = live.state();
        state.turns.front_mut().expect("lead turn").person = true;
        state.spawned = true;
        state.capabilities = Some(crate::event::AgentCapabilities {
            stop: vec!["agent".into()],
            ..Default::default()
        });
    }
    let mut descendant = wb.reader().thread("side").expect("stored session").expect("session");
    descendant.summary.id = "descendant".into();
    descendant.summary.parent_thread_id = Some("side".into());
    wb.store().insert_thread(&descendant).expect("spend tree descendant");
    wb.inner.config.lock().expect("config").orchestration.crew_spend_usd = Some(1.0);

    let child = mixed_child_envelopes(&wb, &live);
    let start = |id: &str| child("turn/started", json!({"turn":{"id":id}}));
    let done = |id: &str| child("turn/completed", json!({"turn":{"id":id,"status":"completed"}}));
    let answer = |id: &str, turn: Option<&str>| child("item/completed", child_final_envelope(id, turn));
    end_mixed_child_from_parent(&wb, &live);
    if matches!(
        prior,
        PriorChildCompletion::BeforeAnswer | PriorChildCompletion::WithoutAnswer
    ) {
        done("A");
    }
    let has_answer = !matches!(
        prior,
        PriorChildCompletion::WithoutAnswer | PriorChildCompletion::AfterSuccessorStartWithoutAnswer
    );
    if has_answer {
        answer("answer", None);
    }
    if matches!(prior, PriorChildCompletion::AfterAnswer) {
        done("A");
    }
    let closed = wb.store().last_event_seq("side").expect("closed transcript");
    if !matches!(
        prior,
        PriorChildCompletion::Missing
            | PriorChildCompletion::AfterSuccessorStart
            | PriorChildCompletion::AfterSuccessorStartWithoutAnswer
    ) {
        // Replaying the closed generation cannot make it stoppable again or write another terminal row.
        done("A");
        if matches!(prior, PriorChildCompletion::WithoutAnswer) {
            start("A");
        }
        assert!(live.state().book.running_agents(true).is_empty());
        assert_eq!(
            wb.store().last_event_seq("side").expect("no duplicate terminal"),
            closed
        );
    }

    wb.count_call("side", &live, "fixture-model", &Usage::default());
    assert!(wb.tripped("side"));
    start("B");
    assert_eq!(live.state().book.running_agents(true), ["child"]);
    assert!(live.state().background.contains("child"));
    start("B");
    let request = tokio::time::timeout(std::time::Duration::from_secs(1), input.recv())
        .await
        .expect("spend trip requested a stop")
        .expect("stop input");
    let crate::Input::Line(request) = request else {
        panic!("expected native stop request")
    };
    let request: serde_json::Value = serde_json::from_str(&request).expect("native request");
    assert_eq!(request["method"], "turn/interrupt");
    assert_eq!(request["params"], json!({"threadId":"child","turnId":"B"}));
    assert!(live.state().turns.front().is_some_and(|turn| turn.person));
    read_native(&wb, &live, json!({"id":request["id"],"result":{}}).to_string());

    if matches!(prior, PriorChildCompletion::Missing) {
        answer("answer", Some("B"));
    } else {
        done("A");
        start("A");
        answer("answer", Some("A"));
    }
    assert_eq!(child_text_count(&wb, "answer"), usize::from(has_answer));
    child(
        "item/agentMessage/delta",
        json!({"turnId":"B","itemId":"fresh","delta":"New text"}),
    );
    let messages = wb.thread_stream("side", closed).expect("successor").messages;
    if matches!(prior, PriorChildCompletion::Missing) {
        assert!(messages.is_empty(), "a possible replay must stay out of live text");
    } else {
        assert_eq!(messages[0].text, "New text");
    }
    answer("fresh", Some("B"));
    done("B");
    let finished = wb.store().last_event_seq("side").expect("successor completed");
    done("B");
    assert_eq!(
        wb.store().last_event_seq("side").expect("no duplicate terminal"),
        finished
    );
    assert!(live.state().book.running_agents(true).is_empty());
    assert!(!live.state().background.contains("child"));
    assert_eq!(child_text_count(&wb, "fresh"), 1);
    tokio::task::yield_now().await;
    assert!(input.try_recv().is_err());
}

#[tokio::test(start_paused = true)]
async fn an_unnamed_child_completion_before_its_answer_preserves_successor_readiness() {
    child_successor_remains_stoppable(PriorChildCompletion::BeforeAnswer).await;
}

#[tokio::test(start_paused = true)]
async fn an_unnamed_child_completion_after_its_answer_preserves_successor_readiness() {
    child_successor_remains_stoppable(PriorChildCompletion::AfterAnswer).await;
}

#[tokio::test(start_paused = true)]
async fn an_unnamed_child_completion_without_answer_cannot_reopen_on_replay() {
    child_successor_remains_stoppable(PriorChildCompletion::WithoutAnswer).await;
}

#[tokio::test(start_paused = true)]
async fn a_child_successor_with_no_prior_turn_id_remains_stoppable() {
    child_successor_remains_stoppable(PriorChildCompletion::Missing).await;
}

#[tokio::test(start_paused = true)]
async fn identifying_the_prior_child_after_successor_start_releases_successor_text() {
    child_successor_remains_stoppable(PriorChildCompletion::AfterSuccessorStart).await;
}

#[tokio::test(start_paused = true)]
async fn identifying_the_prior_child_without_answer_after_successor_start_prevents_replay() {
    child_successor_remains_stoppable(PriorChildCompletion::AfterSuccessorStartWithoutAnswer).await;
}

#[tokio::test(start_paused = true)]
async fn a_delayed_start_can_be_stopped_without_reopening_its_child_draft() {
    let (wb, owner, live, mut input) = codex_fixture();
    {
        let mut state = live.state();
        state.spawned = true;
        state.capabilities = Some(crate::event::AgentCapabilities {
            stop: vec!["agent".into()],
            ..Default::default()
        });
    }
    let child = mixed_child_envelopes(&wb, &live);
    end_mixed_child_from_parent(&wb, &live);
    child("item/completed", child_final_envelope("answer", None));
    let through = wb.store().last_event_seq("side").expect("child closed");
    child("turn/started", json!({"turn":{"id":"A"}}));
    assert_eq!(live.state().book.running_agents(true), ["child"]);
    let stopper = {
        let wb = wb.clone();
        tokio::spawn(async move { wb.task_stop("side", "child").await })
    };
    let request = tokio::time::timeout(std::time::Duration::from_secs(1), input.recv())
        .await
        .expect("manual stop requested")
        .expect("stop input");
    let crate::Input::Line(request) = request else {
        panic!("expected native stop request")
    };
    let request: serde_json::Value = serde_json::from_str(&request).expect("native request");
    assert_eq!(request["method"], "turn/interrupt");
    assert_eq!(request["params"], json!({"threadId":"child","turnId":"A"}));
    read_native(&wb, &live, json!({"id":request["id"],"result":{}}).to_string());
    stopper.await.expect("stop task joined").expect("manual stop confirmed");

    child(
        "item/agentMessage/delta",
        json!({"turnId":"A","itemId":"tail","delta":"Old text"}),
    );
    child("item/completed", child_final_envelope("answer", Some("A")));
    wb.flush_due_replies("side", &live, Instant::now() + crate::reply_stream::IDLE_FLUSH);
    assert!(wb.thread_stream("side", through).expect("snapshot").messages.is_empty());
    assert!(
        owner
            .emitted
            .lock()
            .expect("live pushes")
            .iter()
            .all(|emit| !matches!(emit, Emit::Delta(delta) if delta.id == "tail"))
    );
    assert_eq!(child_text_count(&wb, "answer"), 1);
    child("turn/completed", json!({"turn":{"id":"A","status":"completed"}}));
    assert!(live.state().book.running_agents(true).is_empty());
    assert!(!live.state().background.contains("child"));
    child("turn/started", json!({"turn":{"id":"A"}}));
    assert!(live.state().book.running_agents(true).is_empty());

    child("turn/started", json!({"turn":{"id":"B"}}));
    child(
        "item/agentMessage/delta",
        json!({"turnId":"B","itemId":"fresh","delta":"New text"}),
    );
    assert_eq!(
        wb.thread_stream("side", through).expect("successor").messages[0].text,
        "New text"
    );
}

#[test]
fn an_empty_child_completion_retires_its_draft_while_the_child_keeps_streaming() {
    let (wb, _, live, _) = codex_fixture();
    for n in 0..4097 {
        wb.append_from("side", &live, text(&format!("finished-{n}")))
            .expect("prior final");
    }
    read_native(
        &wb,
        &live,
        native(
            "item/started",
            "turn",
            json!({
                "item":{"type":"subAgentActivity","id":"call","kind":"started","agentThreadId":"child","agentPath":"/root/child"}
            }),
        ),
    );
    let child = |method: &str, mut params: serde_json::Value| {
        params["threadId"] = json!("child");
        read_native(&wb, &live, json!({"method":method,"params":params}).to_string());
    };
    let drafts = || {
        let seq = wb.store().last_event_seq("side").expect("latest seq");
        wb.thread_stream("side", seq).expect("current child").messages
    };
    child("turn/started", json!({"turn":{"id":"A"}}));
    child(
        "item/started",
        json!({"turnId":"A","item":{"type":"agentMessage","id":"empty"}}),
    );
    child(
        "item/agentMessage/delta",
        json!({"turnId":"A","itemId":"empty","delta":"Visible first"}),
    );
    assert_eq!(drafts()[0].text, "Visible first");
    child(
        "item/completed",
        json!({"turnId":"A","item":{"type":"agentMessage","id":"empty","text":" "}}),
    );
    assert!(drafts().is_empty());
    child(
        "item/started",
        json!({"turnId":"A","item":{"type":"agentMessage","id":"empty"}}),
    );
    child(
        "item/agentMessage/delta",
        json!({"turnId":"A","itemId":"empty","delta":"Late tail"}),
    );
    child(
        "item/agentMessage/delta",
        json!({"turnId":"A","itemId":"fresh","delta":"Next draft without start"}),
    );
    assert_eq!(
        drafts().iter().map(|message| message.text.as_str()).collect::<Vec<_>>(),
        ["Next draft without start"]
    );
}

#[tokio::test(start_paused = true)]
async fn a_unique_untagged_echo_waits_for_success_and_leaves_drafts_open() {
    let (wb, _, live, mut input) = codex_fixture();
    read_native(&wb, &live, native_delta("continuing", "Existing reply"));
    let seq = queue_follow_up(&wb, "Unique legacy echo").await;
    wb.queue_steer("side", seq).expect("send follow-up");
    let (rpc, client_id) = sent_steer(&mut input);
    let reads = || {
        wb.reader()
            .events_after("side", 0)
            .expect("rows")
            .iter()
            .filter(|row| matches!(row.event, WbEvent::Read { seq: read } if seq == read))
            .count()
    };

    read_native(
        &wb,
        &live,
        native_echo("wrong-turn", "prior", None, &["Unique legacy echo"]),
    );
    read_native(
        &wb,
        &live,
        native_echo("before-success", "turn", None, &["Unique legacy echo"]),
    );
    assert_eq!(reads(), 0);
    read_native(&wb, &live, json!({"id":rpc,"result":{"turnId":"turn"}}).to_string());
    assert_eq!(reads(), 1);
    read_native(
        &wb,
        &live,
        native_echo("duplicate-tagged", "turn", Some(&client_id), &["Unique legacy echo"]),
    );
    assert_eq!(reads(), 1);
    assert_eq!(
        wb.thread_stream("side", 0).expect("uninterrupted snapshot").messages[0].text,
        "Existing reply"
    );
}

#[tokio::test(start_paused = true)]
async fn combined_echo_parts_withdraw_once_before_the_new_sample() {
    let (wb, _owner, live, mut input) = codex_fixture();
    read_native(&wb, &live, native_delta("lead", "Before both steers"));
    let seq = queue_follow_up(&wb, "Same words").await;
    wb.queue_steer("side", seq).expect("send lead follow-up");
    let (person_rpc, person) = sent_steer(&mut input);
    wb.steer_notice("side", "Same words")
        .expect("send notice with identical text");
    let (notice_rpc, notice) = sent_steer(&mut input);
    assert_ne!(person, notice);
    for rpc in [person_rpc, notice_rpc] {
        read_native(&wb, &live, json!({"id":rpc,"result":{"turnId":"turn"}}).to_string());
    }
    read_native(&wb, &live, native_echo("untagged", "turn", None, &["Same words"]));
    assert_eq!(
        wb.thread_stream("side", 0).expect("before exact receipts").messages[0].id,
        "lead"
    );

    read_native(
        &wb,
        &live,
        native_echo("notice", "turn", Some(&notice), &["Same words"]),
    );
    assert!(
        !wb.thread_stream("side", 0)
            .expect("after notice receipt")
            .events
            .iter()
            .any(|row| matches!(row.event, WbEvent::Read { seq: read } if seq == read))
    );
    read_native(&wb, &live, native_start("new"));
    read_native(&wb, &live, native_delta("new", "After the newer steer"));
    read_native(
        &wb,
        &live,
        native_echo("person", "turn", Some(&person), &["Same words", "Second part"]),
    );
    read_native(
        &wb,
        &live,
        native_echo("person", "turn", Some(&person), &["Same words"]),
    );
    let snapshot = wb.thread_stream("side", 0).expect("after duplicate echoes");
    assert_eq!(snapshot.messages.len(), 1);
    assert_eq!(snapshot.messages[0].id, "new");
    assert!(
        snapshot
            .events
            .iter()
            .any(|row| matches!(row.event, WbEvent::Read { seq: read } if seq == read))
    );
}

#[tokio::test(start_paused = true)]
async fn stopping_the_lead_keeps_the_child_snapshot_and_replay_base() {
    let (wb, owner, live) = fixture();
    live.state().spawned = true;
    stream(&wb, &live, "lead", None, "lead text");
    stream(&wb, &live, "child", Some("task"), "child text");
    wb.flush_due_replies("side", &live, Instant::now() + crate::reply_stream::IDLE_FLUSH);
    wb.stop_turn("side", crate::InterruptSource::Person)
        .expect("stop the lead");
    stream(&wb, &live, "lead", None, "late lead text");
    stream(&wb, &live, "child", Some("task"), "child text continues");
    let snapshot = wb.thread_stream("side", 0).expect("child survives");
    assert_eq!(snapshot.messages.len(), 1);
    assert_eq!(snapshot.messages[0].text, "child text continues");
    owner.emitted.lock().expect("emissions").clear();
    wb.events("side", 0).expect("reconnect");
    let due = Instant::now() + crate::reply_stream::IDLE_FLUSH;
    wb.flush_due_replies("side", &live, due);
    wb.flush_due_replies("side", &live, due + crate::reply_stream::IDLE_FLUSH);
    assert!(owner.emitted.lock().expect("emissions").iter().any(|emit| matches!(
        emit, Emit::Delta(delta) if delta.id == "child" && delta.offset.is_none()
    )));
}

#[tokio::test(start_paused = true)]
async fn a_whitespace_final_withdraws_only_its_own_current_turn() {
    let (wb, owner, live, _) = codex_fixture();
    read_native(&wb, &live, native_delta("reply", "Visible"));
    wb.flush_due_replies("side", &live, Instant::now() + crate::reply_stream::IDLE_FLUSH);
    read_native(
        &wb,
        &live,
        native(
            "item/completed",
            "older",
            json!({"item":{"type":"agentMessage","id":"reply","text":"stale"}}),
        ),
    );
    assert_eq!(
        wb.thread_stream("side", 0)
            .expect("draft survived stale final")
            .messages[0]
            .text,
        "Visible"
    );
    read_native(&wb, &live, native_text("reply", "  \n"));
    let snapshot = wb.thread_stream("side", 0).expect("blank final");
    assert!(snapshot.messages.is_empty());
    assert!(
        snapshot
            .events
            .iter()
            .all(|row| !matches!(row.event, WbEvent::Text { .. }))
    );
    assert!(owner.emitted.lock().expect("fixture emissions").iter().any(|emit| matches!(
        emit, Emit::Delta(delta) if delta.id == "reply" && matches!(delta.update(), crate::event::DeltaUpdate::Withdraw(_))
    )));
}

#[tokio::test(start_paused = true)]
async fn a_previous_codex_turn_cannot_reopen_an_abandoned_item() {
    let (wb, owner, live, _) = codex_fixture();
    read_native(&wb, &live, native_delta("abandoned", "Before withdrawal"));
    read_native(&wb, &live, native_text("abandoned", "  "));
    read_native(
        &wb,
        &live,
        native(
            "turn/completed",
            "turn",
            json!({
                "turn":{"id":"turn","status":"completed"}
            }),
        ),
    );
    read_native(
        &wb,
        &live,
        native_text("abandoned", "Delayed authority from closed turn"),
    );
    read_native(
        &wb,
        &live,
        native(
            "turn/started",
            "next",
            json!({
                "turn":{"id":"next","status":"inProgress"}
            }),
        ),
    );
    read_native(&wb, &live, native_start("abandoned"));
    read_native(&wb, &live, native_delta("abandoned", "Late tail"));
    read_native(
        &wb,
        &live,
        native(
            "item/started",
            "next",
            json!({
                "item":{"type":"agentMessage","id":"fresh"}
            }),
        ),
    );
    read_native(
        &wb,
        &live,
        native(
            "item/agentMessage/delta",
            "next",
            json!({
                "itemId":"fresh","delta":"Current reply"
            }),
        ),
    );
    wb.flush_due_replies("side", &live, Instant::now() + crate::reply_stream::IDLE_FLUSH);
    let snapshot = wb.thread_stream("side", 0).expect("snapshot after next turn starts");
    assert_eq!(
        snapshot
            .messages
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>(),
        ["fresh"]
    );
    assert!(
        !snapshot
            .events
            .iter()
            .any(|row| matches!(&row.event, WbEvent::Text { id, .. } if id == "abandoned"))
    );
    assert!(!owner.emitted.lock().expect("live updates").iter().any(|emit| matches!(
        emit, Emit::Delta(delta) if delta.id == "abandoned" && !delta.text.is_empty()
    )));
}

#[tokio::test(start_paused = true)]
async fn a_throttled_word_keeps_its_reconnect_resend() {
    let (wb, owner, live) = fixture();
    wb.set_reply_streaming(crate::reply_stream::ReplyStreaming::Word);
    stream(&wb, &live, "reply", None, "One");
    wb.events("side", 0).expect("force a full replay");
    live.state().last_delta.insert(None, Instant::now());
    stream(&wb, &live, "reply", None, "One more");
    wb.flush_due_replies("side", &live, Instant::now() + std::time::Duration::from_secs(1));
    let emitted = owner.emitted.lock().expect("fixture emissions");
    assert!(emitted.iter().any(|emit| matches!(
        emit, Emit::Delta(delta) if delta.id == "reply" && delta.text == "One more" && delta.offset.is_none()
    )));
}

#[tokio::test(start_paused = true)]
async fn late_finalized_deltas_do_not_create_a_turn_or_reach_either_stream() {
    let (wb, owner, live) = fixture_for(SessionAgent::Codex);
    stream(&wb, &live, "finished", Some("child"), "Child still writing");
    stream(&wb, &live, "finished", None, "Lead writing");
    wb.handle("side", &live, Out::Event(text("finished")))
        .expect("final text");
    wb.handle(
        "side",
        &live,
        Out::Result {
            total_cost_usd: None,
            duration_ms: 0,
            error: None,
            interrupted: false,
            context_window: None,
        },
    )
    .expect("turn end");
    stream(&wb, &live, "finished", None, "late lead tail");
    wb.flush_due_replies("side", &live, Instant::now() + crate::reply_stream::IDLE_FLUSH);
    let snapshot = wb.thread_stream("side", 0).expect("snapshot");
    assert_eq!(snapshot.messages.len(), 1);
    assert_eq!(snapshot.messages[0].parent.as_deref(), Some("child"));
    assert_eq!(
        snapshot
            .events
            .iter()
            .filter(|row| matches!(row.event, WbEvent::TurnStart { .. }))
            .count(),
        1
    );
    assert!(
        owner
            .emitted
            .lock()
            .expect("emissions")
            .iter()
            .all(|emit| { !matches!(emit, Emit::Delta(delta) if delta.id == "finished" && delta.parent.is_none()) })
    );
}

#[tokio::test(start_paused = true)]
async fn a_steered_turn_cannot_flush_its_draft_after_completion() {
    let (wb, owner, live) = fixture();
    let delta = |id: &str, parent: Option<&str>| Out::Delta {
        id: id.into(),
        parent: parent.map(str::to_string),
        text: "Some unfinished text".into(),
    };
    wb.handle("side", &live, delta("abandoned", None))
        .expect("initial stream");
    let seq = wb
        .send_logged(
            "side",
            "Follow up",
            vec![],
            None,
            true,
            crate::SendContext {
                queued: true,
                ..Default::default()
            },
        )
        .await
        .expect("queue follow-up")
        .expect("queued row");
    wb.queue_steer("side", seq).expect("send queued follow-up now");
    wb.handle(
        "side",
        &live,
        Out::Taken {
            texts: vec!["Follow up".into()],
        },
    )
    .expect("agent takes the steer");
    wb.handle("side", &live, delta("abandoned", Some("task")))
        .expect("concurrent child stream");
    wb.handle("side", &live, Out::Event(text("answer")))
        .expect("final answer lands");
    wb.handle(
        "side",
        &live,
        Out::Result {
            total_cost_usd: None,
            duration_ms: 0,
            error: None,
            interrupted: false,
            context_window: None,
        },
    )
    .expect("turn completes");

    let saved = wb.reader().events_after("side", 0).expect("saved transcript");
    assert!(
        saved
            .iter()
            .any(|stored| matches!(stored.event, WbEvent::Read { seq: read } if read == seq))
    );
    let saved_texts: Vec<_> = saved
        .iter()
        .filter_map(|stored| match &stored.event {
            WbEvent::Text { id, .. } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(saved_texts, ["answer"]);

    // Run the timer's work at its deadline without waiting for wall time.
    owner
        .locked_delta_producer
        .set(Arc::downgrade(&live))
        .expect("one timer producer");
    wb.flush_due_replies("side", &live, Instant::now() + crate::reply_stream::IDLE_FLUSH);

    let emitted = owner.emitted.lock().expect("fixture emissions");
    let end = emitted
        .iter()
        .position(|emit| {
            matches!(emit,
                Emit::Event(stored) if matches!(stored.event, WbEvent::TurnEnd { .. })
            )
        })
        .expect("live turn end");
    let late: Vec<_> = emitted[end + 1..]
        .iter()
        .filter_map(|emit| match emit {
            Emit::Delta(delta) => Some((delta.id.as_str(), delta.parent.as_deref())),
            _ => None,
        })
        .collect();
    assert_eq!(late, [("abandoned", Some("task"))]);
    assert!(!emitted[..end].iter().any(|emit| matches!(emit,
        Emit::Delta(delta) if delta.id == "abandoned" && delta.parent.is_none()
    )));
}
#[test]
fn coherent_snapshot_survives_log_reads_and_final_text_removes_exact_partial() {
    let (wb, _, live) = fixture();
    // Full cumulative text is kept even inside the ordinary50ms sent-delta throttle.
    live.state().last_delta.insert(
        Some("child".into()),
        Instant::now() + std::time::Duration::from_secs(60),
    );
    wb.handle(
        "side",
        &live,
        Out::Delta {
            id: "m".into(),
            parent: Some("child".into()),
            text: "Hé😀".into(),
        },
    )
    .expect("child delta handled before throttle");
    wb.partial_delta("side", &live, "main", None, "main partial");
    assert!(crate::api::COMMANDS.contains(&"wb_thread_stream"));
    let snapshot = wb.thread_stream("side", 0).expect("initial coherent stream snapshot");
    assert_eq!(snapshot.messages.len(), 2);
    wb.events("side", 0).expect("durable event read");
    assert_eq!(
        wb.thread_stream("side", 0)
            .expect("logical snapshot after durable read")
            .messages,
        snapshot.messages
    );
    let final_row = wb
        .append_from("side", &live, text("main"))
        .expect("main final text appended");
    let snapshot = wb.thread_stream("side", 0).expect("snapshot after main final text");
    assert_eq!(snapshot.through_seq, final_row.seq);
    assert!(
        snapshot
            .events
            .iter()
            .any(|event| matches!(&event.event,WbEvent::Text{id,..} if id=="main"))
    );
    assert!(snapshot.messages.iter().all(|message| message.id != "main"));
    assert_eq!(snapshot.messages[0].parent.as_deref(), Some("child"));
    wb.partial_delta("side", &live, "main", None, "late same message");
    assert!(
        wb.thread_stream("side", 0)
            .expect("snapshot after late finalized delta")
            .messages
            .iter()
            .all(|message| message.id != "main")
    );
    let wire = serde_json::to_string(&snapshot).expect("snapshot serializes without credentials");
    assert!(!wire.contains("person-a") && !wire.contains("scope-a"));
    assert!(live.state().nexus_session.is_none()); // plan/no Nexus session ID does not prevent a run incarnation.
}
#[test]
fn restart_reservation_does_not_wait_for_state_while_holding_the_registry() {
    let (wb, _, live) = fixture();
    live.state().initialized = true;
    let limit = std::time::Duration::from_secs(2);
    let control_limit = std::time::Duration::from_secs(8);
    let (state_held, state_ready) = std::sync::mpsc::channel();
    let (finish_interrupt, interrupt_store) = std::sync::mpsc::channel();
    let interrupt = wb.clone();
    let interrupt_task = std::thread::spawn(move || {
        let _state = live.state();
        state_held.send(()).expect("state held");
        interrupt_store
            .recv_timeout(control_limit)
            .expect("interrupt can take store");
        let _store = interrupt.store();
    });
    state_ready.recv_timeout(limit).expect("interrupt holds state");

    let (store_held, store_ready) = std::sync::mpsc::channel();
    let (try_registry, registry_ready) = std::sync::mpsc::channel();
    let append = wb.clone();
    let append_task = std::thread::spawn(move || {
        let _store = append.store();
        store_held.send(()).expect("store held");
        registry_ready
            .recv_timeout(control_limit)
            .expect("append can take registry");
        append.inner.live.try_lock().is_ok()
    });
    store_ready.recv_timeout(limit).expect("append holds store");

    let (result, complete) = std::sync::mpsc::channel();
    let restart = wb.clone();
    let restart_task = std::thread::spawn(move || {
        let _ = result.send((
            restart.reserve_update_restart(),
            restart.update_restart_sessions(),
            restart.reserve_confirmed_update_restart(&[]),
        ));
    });
    let while_contended = complete.recv_timeout(limit);
    finish_interrupt.send(()).expect("let interrupt take the store");
    try_registry.send(()).expect("let append take the registry");
    let registry_available = append_task.join().expect("append returns");
    interrupt_task.join().expect("interrupt returns");
    restart_task.join().expect("reservation returns");

    assert!(
        registry_available,
        "restart reservation blocked an append holding the store"
    );
    let (idle, preview, confirmed) = while_contended.expect("restart calls return while state is held");
    assert!(idle.is_err() && preview.is_err() && confirmed.is_err());
    assert!(!wb.inner.update_restart.load(std::sync::atomic::Ordering::SeqCst));
    wb.reserve_update_restart()
        .expect("a later attempt reserves the idle restart");
}

#[test]
fn old_producer_delta_and_final_event_cannot_mutate_replacement_cut() {
    let (wb, owner, old) = fixture();
    wb.partial_delta("side", &old, "m", None, "old");
    let old_incarnation = wb.thread_stream("side", 0).expect("old producer snapshot").incarnation;
    let fresh = producer();
    wb.inner
        .live
        .lock()
        .expect("replacement producer registry")
        .insert("side".into(), fresh.clone());
    wb.partial_delta("side", &fresh, "m", None, "current");
    wb.reply_delta("side", &old, ("m".into(), None), "old late delta");
    wb.flush_due_replies("side", &old, Instant::now() + crate::reply_stream::IDLE_FLUSH);
    assert!(
        !owner
            .emitted
            .lock()
            .expect("fixture emissions")
            .iter()
            .any(|emit| matches!(emit, Emit::Delta(_)))
    );
    assert!(wb.append_from("side", &old, text("m")).is_err());
    wb.handle("side", &old, Out::Event(text("m")))
        .expect("retired producer output ignored");
    let cut = wb.thread_stream("side", 0).expect("replacement coherent snapshot");
    assert_ne!(cut.incarnation, old_incarnation);
    assert_eq!(cut.messages[0].text, "current");
    assert!(cut.events.is_empty());
}
#[tokio::test(start_paused = true)]
async fn a_hidden_withdrawal_is_private_and_does_not_reappear_after_reload() {
    let (wb, owner, live) = fixture();
    wb.set_reply_streaming(crate::reply_stream::ReplyStreaming::Word);
    stream(&wb, &live, "private", None, "Visible text");
    wb.flush_due_replies("side", &live, Instant::now() + crate::reply_stream::IDLE_FLUSH);
    let take_pushes = || std::mem::take(&mut *owner.emitted.lock().expect("fixture pushes"));
    assert!(take_pushes().iter().any(|emit| matches!(
        emit, Emit::Delta(delta) if delta.id == "private" && delta.text == "Visible text"
    )));

    wb.set_scope("scope-b");
    assert!(wb.thread_stream("side", 0).is_err());
    wb.handle(
        "side",
        &live,
        Out::DraftInterrupted {
            ids: vec!["private".into()],
        },
    )
    .expect("hidden withdrawal");
    assert!(take_pushes().is_empty());

    wb.set_scope("scope-a");
    assert!(wb.thread_stream("side", 0).expect("restored scope").messages.is_empty());
    wb.events("side", 0).expect("reload the screen");
    wb.flush_due_replies("side", &live, Instant::now() + crate::reply_stream::IDLE_FLUSH);
    assert!(take_pushes().is_empty());
}

#[test]
fn frozen_identity_scope_and_cursor_are_checked_by_the_owner() {
    let (wb, owner, live) = fixture();
    wb.partial_delta("side", &live, "m", None, "private");
    *owner.identity.lock().expect("fixture identity revocation lock") = "person-b".into();
    assert!(wb.thread_stream("side", 0).is_err());
    *owner.identity.lock().expect("fixture identity restoration lock") = "person-a".into();
    wb.set_scope("scope-b");
    assert!(wb.thread_stream("side", 0).is_err());
    wb.set_scope("scope-a");
    assert_eq!(
        wb.thread_stream("side", 0)
            .expect("authorized snapshot after scope restoration")
            .messages[0]
            .text,
        "private"
    );
    assert!(wb.thread_stream("side", -1).is_err());
    assert!(wb.thread_stream("side", 99).is_err());
}
#[test]
fn interrupt_then_new_turn_on_same_producer_resumes_partials() {
    let (wb, _, live) = fixture();
    live.state().spawned = true;
    wb.partial_delta("side", &live, "old", None, "before stop");
    wb.interrupt("side").expect("fixture interrupt succeeds");
    assert!(
        wb.thread_stream("side", 0)
            .expect("snapshot after interrupt")
            .messages
            .is_empty()
    );
    // An interactive process can remain alive after an interrupt. The next authorized turn starts
    // on its first delta, which must survive the TurnStart/reset boundary in the real handler.
    live.state().stop = None;
    wb.person_turn_begins("side");
    wb.handle(
        "side",
        &live,
        Out::Delta {
            id: "next".into(),
            parent: None,
            text: "next partial".into(),
        },
    )
    .expect("first resumed delta handled");
    assert_eq!(
        wb.thread_stream("side", 0)
            .expect("first resumed partial snapshot")
            .messages[0]
            .text,
        "next partial"
    );
    wb.append_from(
        "side",
        &live,
        WbEvent::TurnEnd {
            turn_id: "next-turn".into(),
            status: TurnStatus::Interrupted,
            cost_usd: None,
            duration_ms: 1,
            error: None,
            cursor: None,
        },
    )
    .expect("resumed turn final event appended");
    assert!(
        wb.thread_stream("side", 0)
            .expect("snapshot after resumed turn completion")
            .messages
            .is_empty()
    );
}
#[test]
fn catchup_is_incremental_and_withholds_partials_until_all_completions_are_read() {
    let (wb, _, live) = fixture();
    for _ in 0..260 {
        wb.append_from("side", &live, WbEvent::Notice { text: "row".into() })
            .expect("catchup notice appended");
    }
    wb.partial_delta("side", &live, "m", None, "current");
    let first = wb.thread_stream("side", 0).expect("first bounded catchup snapshot");
    assert!(first.more);
    assert_eq!(first.events.len(), 256);
    assert!(first.messages.is_empty());
    let next = wb
        .thread_stream("side", first.events.last().expect("first catchup page has events").seq)
        .expect("remaining catchup snapshot");
    assert!(!next.more);
    assert_eq!(next.events.len(), 4);
    assert_eq!(next.messages[0].text, "current");
}
#[tokio::test]
async fn retired_finish_still_disposes_its_own_session_without_publishing_over_replacement() {
    let (wb, owner, old) = fixture();
    old.state().nexus_session = Some("old-run-session".into());
    let fresh = producer();
    wb.inner
        .live
        .lock()
        .expect("replacement producer registry")
        .insert("side".into(), fresh.clone());
    wb.partial_delta("side", &fresh, "m", None, "new");
    wb.finish("side", &old, (0, None), Instant::now()).await;
    assert_eq!(
        &*owner.ended.lock().expect("ended-session receipt lock"),
        &["old-run-session"]
    );
    assert!(Arc::ptr_eq(
        &wb.live("side").expect("replacement producer remains registered"),
        &fresh
    ));
    assert_eq!(
        wb.thread_stream("side", 0)
            .expect("replacement snapshot after retired cleanup")
            .messages[0]
            .text,
        "new"
    );
}
#[test]
fn logical_partial_has_a_bounded_size_and_keeps_subagents_separate() {
    let mut partial = Partial::default();
    partial.delta("m", None, "main");
    partial.delta("m", Some("child"), "child");
    assert_eq!(partial.messages.len(), 2);
    partial.event(&text("m"));
    assert_eq!(partial.messages.len(), 1);
    partial.delta("huge", None, &"x".repeat(1024 * 1024 + 1));
    assert_eq!(partial.messages.len(), 1);
    partial.event(&serde_json::from_value::<WbEvent>(json!({"kind":"task","taskId":"t","toolUseId":"child","taskType":"local_agent","status":"completed","description":""})).expect("valid completed subagent task event"));
    assert!(partial.messages.is_empty());
}

#[test]
fn a_large_history_preserves_open_children_and_accepts_started_replies() {
    let mut partial = Partial::default();
    partial.delta("child-message", Some("child"), "still going");
    for n in 0..4100 {
        partial.event(&text(&format!("m-{n}")));
    }
    assert_eq!(partial.messages[0].parent.as_deref(), Some("child"));
    for turn in ["next", "later"] {
        partial.event(&WbEvent::TurnStart { turn_id: turn.into() });
        assert!(!partial.delta("m-0", None, "late finalized output"));
        partial.started("m-0".into(), None);
        assert!(!partial.delta("m-0", None, "repeated explicit start"));
        partial.started(turn.into(), None);
        assert!(partial.delta(turn, None, "fresh lead"));
        partial.event(&text(turn));
        assert!(!partial.delta(turn, None, "late tail"));
    }
    assert_eq!(partial.messages.len(), 1);
    assert!(partial.delta("child-message", Some("child"), "still going after both turns"));
    partial.started("fresh-child".into(), Some("child".into()));
    assert!(partial.delta("fresh-child", Some("child"), "fresh child message"));
}

#[test]
fn a_replayed_start_after_ledger_saturation_checks_final_text_in_the_store() {
    let (wb, _, live) = fixture();
    // This row predates the producer's partial ledger and must not reject a reused local ID.
    wb.store()
        .append("side", 0, &text("new"))
        .expect("prior producer final");
    for n in 0..4100 {
        wb.append_from("side", &live, text(&format!("m-{n}")))
            .expect("durable final");
    }
    for id in ["m-0", "m-4099", "new"] {
        wb.start_partial("side", &live, id.into(), None).expect("opening");
        wb.reply_delta("side", &live, (id.into(), None), id);
    }
    let partial = live.partial.lock().expect("live partial");
    assert_eq!(
        partial
            .messages
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>(),
        ["new"]
    );
}

#[test]
fn a_failed_history_lookup_does_not_drop_the_next_output_in_the_batch() {
    let (wb, _, live) = fixture();
    for n in 0..4097 {
        wb.append_from("side", &live, text(&format!("old-{n}")))
            .expect("prior final");
    }
    let store = wb.store();
    assert!(
        !store
            .has_final_reply("side", 1, "missing", None)
            .expect("build the optional index")
    );
    store.drop_final_reply_index_for_test();
    drop(store);

    wb.outs(
        "side",
        &live,
        vec![
            Out::DraftStarted {
                id: "unknown".into(),
                parent: None,
            },
            Out::Delta {
                id: "unknown".into(),
                parent: None,
                text: "fresh reply".into(),
            },
            Out::DraftStarted {
                id: "old-4096".into(),
                parent: None,
            },
            Out::Delta {
                id: "old-4096".into(),
                parent: None,
                text: "replayed final".into(),
            },
            Out::Event(text("durable-after-lookup")),
        ],
    )
    .expect("a lookup failure is local to the draft");
    let rows = wb.reader().events_after("side", 0).expect("durable log");
    let through = rows.last().expect("durable tail").seq;
    let snapshot = wb.thread_stream("side", through).expect("fallback snapshot");
    assert_eq!(
        snapshot
            .messages
            .iter()
            .map(|draft| draft.text.as_str())
            .collect::<Vec<_>>(),
        ["fresh reply"]
    );
    assert!(rows.iter().any(|row| matches!(
        &row.event, WbEvent::Text { id, .. } if id == "durable-after-lookup"
    )));
}

#[test]
fn too_many_abandoned_ids_blocks_new_lead_starts_until_turn_end() {
    let mut partial = Partial::default();
    let ids = (0..=super::MAX_DRAFTS)
        .map(|n| format!("interrupted-{n}"))
        .collect::<Vec<_>>();
    partial.settle(&crate::draft_boundary::DraftBoundary::interruption(
        crate::draft_boundary::DraftTarget::LeadItems(&ids),
    ));
    partial.started("interrupted-4096".into(), None);
    assert!(!partial.delta("interrupted-4096", None, "late lead tail"));
    partial.started("interrupted-4096".into(), Some("child".into()));
    assert!(partial.delta("interrupted-4096", Some("child"), "same-ID child"));
    partial.settle(&crate::draft_boundary::DraftBoundary::turn_end());
    partial.started("fresh".into(), None);
    assert!(partial.delta("fresh", None, "next turn"));
    assert!(!partial.delta("interrupted-4096", None, "earlier tail"));
}

#[test]
fn concurrent_final_append_and_snapshot_never_describe_finalized_text_as_live() {
    let (wb, _, live) = fixture();
    for n in 0..32 {
        let id = format!("m-{n}");
        wb.partial_delta("side", &live, &id, None, "partial");
        let snapshot = std::thread::scope(|scope| {
            let final_row = scope.spawn(|| wb.append_from("side", &live, text(&id)).expect("append final text"));
            let read = scope.spawn(|| wb.thread_stream("side", 0).expect("concurrent coherent snapshot"));
            let snapshot = read.join().expect("snapshot reader thread completes");
            final_row.join().expect("final append thread completes");
            snapshot
        });
        let completed = snapshot
            .events
            .iter()
            .any(|row| matches!(&row.event,WbEvent::Text{id:done,..} if done==&id));
        if completed {
            assert!(snapshot.messages.iter().all(|message| message.id != id));
        }
    }
}
