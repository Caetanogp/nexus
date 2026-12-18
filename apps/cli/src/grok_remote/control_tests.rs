//! The control against a fake Grok leader: the messages Grok 1.0.112 sends and takes, as `grok agent --leader stdio`
//! answered them beside a TUI on the same leader.

use tokio::io::{BufReader, DuplexStream, ReadHalf, WriteHalf};

use super::*;

const SESSION: &str = "1b2aef36-0000-4000-8000-00000000a003";
const CALL: &str = "call-732ccdbe-1bd8-4737-92ce-ab73c660eb03-1";

struct Fake {
    read: BufReader<ReadHalf<DuplexStream>>,
    write: WriteHalf<DuplexStream>,
}

impl Fake {
    async fn next(&mut self) -> Value {
        let mut line = String::new();
        let read = tokio::time::timeout(Duration::from_secs(5), self.read.read_line(&mut line)).await;
        assert!(matches!(read, Ok(Ok(n)) if n > 0), "the control sent nothing");
        serde_json::from_str(&line).expect("JSON")
    }

    async fn send(&mut self, value: Value) {
        let line = format!("{value}\n");
        self.write.write_all(line.as_bytes()).await.expect("send");
    }

    /// Takes the control's next request, checks its method, and answers it.
    async fn answer(&mut self, method: &str, result: Value) -> Value {
        let request = self.next().await;
        assert_eq!(request["method"], method, "{request}");
        self.send(json!({"jsonrpc": "2.0", "id": request["id"], "result": result}))
            .await;
        request
    }

    async fn update(&mut self, method: &str, update: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": {"sessionId": SESSION, "update": update}}))
            .await;
    }

    /// Grok asks for permission to run a command, as request `id` on this connection.
    async fn ask(&mut self, id: u64, call: &str) {
        self.send(
            json!({"jsonrpc": "2.0", "id": id, "method": "session/request_permission", "params": {
                "sessionId": SESSION,
                "toolCall": {"toolCallId": call, "kind": "execute", "title": "Execute `rm -rf ./probe`",
                    "rawInput": {"variant": "Bash", "command": "rm -rf ./probe", "description": "Remove probe"}},
                "options": [
                    {"optionId": "allow-once", "kind": "allow_once"},
                    {"optionId": "reject-once", "kind": "reject_once"},
                    {"optionId": "reject-always-command", "kind": "reject_always"},
                    {"optionId": "enable-always-approve", "kind": "allow_once"},
                ],
            }}),
        )
        .await;
    }
}

struct Joined {
    control: Arc<Control>,
    fake: Fake,
    events: mpsc::UnboundedReceiver<WbEvent>,
    stop: watch::Sender<bool>,
    _conversation: watch::Sender<Option<String>>,
}

async fn joined() -> Joined {
    let (near, far) = tokio::io::duplex(1 << 16);
    let (near_read, near_write) = tokio::io::split(near);
    let (far_read, far_write) = tokio::io::split(far);
    let mut fake = Fake {
        read: BufReader::new(far_read),
        write: far_write,
    };
    let pipe = Mutex::new(Some(Pipe {
        read: Box::new(BufReader::new(near_read)),
        write: Box::new(near_write),
        child: None,
    }));
    let connect = move || {
        pipe.lock()
            .expect("pipe")
            .take()
            .ok_or_else(|| std::io::Error::other("one connection only"))
    };
    let (events, read) = mpsc::unbounded_channel();
    let control = Control::new(std::path::Path::new("/repo"), events);
    let (conversation, known) = watch::channel(None);
    let (stop, stopped) = watch::channel(false);
    tokio::spawn(control.clone().run(connect, known, stopped));
    assert!(!control.ready(), "read-only until the log knows the conversation");
    conversation.send(Some(SESSION.into())).expect("conversation");
    fake.answer("initialize", json!({"protocolVersion": 1})).await;
    let load = fake.answer("session/load", json!({"configOptions": []})).await;
    assert_eq!(
        load["params"],
        json!({"sessionId": SESSION, "cwd": "/repo", "mcpServers": []})
    );
    for _ in 0..100 {
        if control.ready() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(control.ready(), "ready once the session is loaded");
    Joined {
        control,
        fake,
        events: read,
        stop,
        _conversation: conversation,
    }
}

async fn event(read: &mut mpsc::UnboundedReceiver<WbEvent>) -> WbEvent {
    tokio::time::timeout(Duration::from_secs(5), read.recv())
        .await
        .expect("an event")
        .expect("open")
}

fn perform(control: &Arc<Control>, action: Action) -> tokio::task::JoinHandle<Result<(), String>> {
    let control = control.clone();
    tokio::spawn(async move { control.perform("t_local", None, action).await })
}

fn approve(request_id: &str, decision: Decision) -> Action {
    Action::Approve {
        request_id: request_id.into(),
        decision,
        message: None,
        answers: None,
    }
}

#[tokio::test]
async fn the_phone_prompts_stops_and_answers_grok_in_the_tuis_session() {
    let Joined {
        control,
        mut fake,
        events: mut read,
        stop: _stop,
        ..
    } = joined().await;

    let sent = perform(
        &control,
        Action::Send {
            text: "Run the tests".into(),
        },
    );
    let prompt = fake.next().await;
    assert_eq!(prompt["method"], "session/prompt");
    assert_eq!(
        prompt["params"],
        json!({"sessionId": SESSION, "prompt": [{"type": "text", "text": "Run the tests"}]})
    );
    // Grok answers a prompt it took only when the turn ends.
    sent.await.expect("task").expect("sent");
    assert!(matches!(event(&mut read).await, WbEvent::Notice { text, .. } if text == notices::SENT));

    // A prompt Grok refuses is the phone's error.
    let refused = perform(&control, Action::Send { text: "again".into() });
    let prompt = fake.next().await;
    fake.send(json!({"jsonrpc": "2.0", "id": prompt["id"], "error": {"code": -32602, "message": "Invalid params"}}))
        .await;
    assert_eq!(refused.await.expect("task"), Err("Invalid params".into()));

    perform(&control, Action::Stop).await.expect("task").expect("stopped");
    let cancel = fake.next().await;
    assert_eq!(
        cancel,
        json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": SESSION}})
    );
    assert!(cancel.get("id").is_none(), "Grok takes cancel only as a notification");
    assert!(matches!(event(&mut read).await, WbEvent::Notice { text, .. } if text == notices::STOPPED));

    fake.ask(0, CALL).await;
    let WbEvent::Approval {
        request_id,
        tool,
        input,
        description,
        ..
    } = event(&mut read).await
    else {
        panic!("an approval")
    };
    assert_eq!(
        (request_id.as_str(), tool.as_str(), description.as_deref()),
        (CALL, "Bash", Some("Remove probe"))
    );
    assert_eq!(input, json!({"command": "rm -rf ./probe"}));
    // "For this session" allows once: Grok's "always" approves every call from then on.
    perform(&control, approve(CALL, Decision::AllowSession))
        .await
        .expect("task")
        .expect("answered");
    assert_eq!(
        fake.next().await,
        json!({"jsonrpc": "2.0", "id": 0, "result": {"outcome": {"outcome": "selected", "optionId": "allow-once"}}})
    );
    assert!(matches!(event(&mut read).await,
        WbEvent::Notice { text, .. } if text == "Your phone allowed Bash."));
    fake.update(
        "_x.ai/session_notification",
        json!({"sessionUpdate": "interaction_resolved", "tool_call_id": CALL}),
    )
    .await;
    assert!(matches!(event(&mut read).await,
        WbEvent::ApprovalResolved { request_id, decision: Decision::Allow, .. } if request_id == CALL));
    assert!(
        perform(&control, approve(CALL, Decision::Deny))
            .await
            .expect("task")
            .is_err()
    );

    fake.ask(1, "call-2").await;
    assert!(matches!(event(&mut read).await, WbEvent::Approval { .. }));
    perform(&control, approve("call-2", Decision::Deny))
        .await
        .expect("task")
        .expect("denied");
    assert_eq!(fake.next().await["result"]["outcome"]["optionId"], "reject-once");
}

#[tokio::test]
async fn a_model_change_sets_the_sessions_model_option() {
    let Joined {
        control,
        mut fake,
        events: mut read,
        stop: _stop,
        ..
    } = joined().await;

    let model = |model: &str| Action::Model { model: model.into() };
    let changed = perform(&control, model("grok-4.7"));
    let set = fake
        .answer(
            "session/set_config_option",
            json!({"configOptions": [{"id": "model", "currentValue": "grok-4.7"}]}),
        )
        .await;
    assert_eq!(
        set["params"],
        json!({"sessionId": SESSION, "configId": "model", "value": "grok-4.7"})
    );
    changed.await.expect("task").expect("changed");
    assert!(matches!(event(&mut read).await, WbEvent::Notice { text, .. } if text.contains("grok-4.7")));

    // Grok 1.0.112 refuses a model it lacks with its reason in `data`: the phone shows the reason.
    let refused = perform(&control, model("no-such-model"));
    let set = fake.next().await;
    fake.send(json!({"jsonrpc": "2.0", "id": set["id"],
        "error": {"code": -32602, "message": "Invalid params", "data": "unknown model id"}}))
        .await;
    assert_eq!(
        refused.await.expect("task"),
        Err("Invalid params: unknown model id".into())
    );
}

#[tokio::test]
async fn a_request_the_tui_answered_reads_as_its_answer_and_an_open_one_expires() {
    let Joined {
        control,
        mut fake,
        events: mut read,
        stop,
        ..
    } = joined().await;

    fake.ask(0, CALL).await;
    assert!(matches!(event(&mut read).await, WbEvent::Approval { .. }));
    fake.update(
        "_x.ai/session_notification",
        json!({"sessionUpdate": "interaction_resolved", "tool_call_id": CALL}),
    )
    .await;
    fake.update(
        "session/update",
        json!({"sessionUpdate": "tool_call_update", "toolCallId": CALL, "status": "failed"}),
    )
    .await;
    assert!(matches!(event(&mut read).await,
        WbEvent::ApprovalResolved { request_id, decision: Decision::Deny, .. } if request_id == CALL));

    fake.ask(1, "call-2").await;
    assert!(matches!(event(&mut read).await, WbEvent::Approval { .. }));
    fake.update(
        "_x.ai/session_notification",
        json!({"sessionUpdate": "interaction_resolved", "tool_call_id": "call-2"}),
    )
    .await;
    // The TUI answered first: the phone's late answer is refused.
    assert!(
        perform(&control, approve("call-2", Decision::Allow))
            .await
            .expect("task")
            .is_err()
    );
    fake.update(
        "session/update",
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "call-2", "status": "in_progress"}),
    )
    .await;
    assert!(matches!(event(&mut read).await,
        WbEvent::ApprovalResolved { request_id, decision: Decision::Allow, .. } if request_id == "call-2"));

    // Another session's request is not this run's.
    fake.send(
        json!({"jsonrpc": "2.0", "id": 2, "method": "session/request_permission",
        "params": {"sessionId": "other", "toolCall": {"toolCallId": "call-x"}, "options": []}}),
    )
    .await;
    assert_eq!(fake.next().await["error"]["code"], -32601);

    // The turn ends before anyone answers: the request expired.
    fake.ask(3, "call-3").await;
    assert!(matches!(event(&mut read).await, WbEvent::Approval { .. }));
    fake.update(
        "_x.ai/session_notification",
        json!({"sessionUpdate": "turn_completed", "stop_reason": "cancelled"}),
    )
    .await;
    assert!(matches!(event(&mut read).await,
        WbEvent::ApprovalResolved { request_id, decision: Decision::Expired, .. } if request_id == "call-3"));

    // The connection ends: an open request can no longer be answered from here.
    fake.ask(4, "call-4").await;
    assert!(matches!(event(&mut read).await, WbEvent::Approval { .. }));
    drop(fake);
    assert!(matches!(event(&mut read).await,
        WbEvent::ApprovalResolved { request_id, decision: Decision::Expired, .. } if request_id == "call-4"));
    assert!(!control.ready());
    let _ = stop.send(true);
}
