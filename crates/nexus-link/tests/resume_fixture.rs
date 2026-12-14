//! The shared resume fixture (`packages/kit/src/link/resume-v1.fixture.json`, LINK.md Reliability): the plaintext JSON
//! messages, before Noise, of link 1 with numbered messages and acks, a drop with unacked messages both ways, link 2
//! with `auth.resume` → `hello.resumed: true` → both replays → numbering that goes on, and link 3 whose resume fails
//! (`resumed: false`). Two numbering cores make it; this test checks the committed file
//! (`NEXUS_LINK_WRITE_FIXTURE=1` writes it), then replays it against the computer's sessions.

use std::sync::Arc;
use std::time::Duration;

use nexus_link::channel::{Accepted, Link, Out};
use nexus_link::message::{Auth, Hello, Message, RESUME};
use nexus_link::session::{Core, Sessions};
use serde_json::{Value, json};
use tokio::sync::mpsc;

const SESSION: &str = "AAECAwQFBgcICQoLDA0ODw";
const NEW_SESSION: &str = "EBESExQVFhcYGRobHB0eHw";
const THREAD: &str = "0193a1b2-c3d4-7e5f-8a9b-1c1d2e3f4a5b";
const OTHER_THREAD: &str = "0193a1b2-c3d4-7e5f-8a9b-2c1d2e3f4a5b";
const COMMAND: &str = "0193a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b";

fn hello(session: &str, resumed: bool, n: Option<u64>) -> Value {
    let mut hello = json!({
        "type": "hello", "name": "Fixture Mac", "generation": 7, "capabilities": ["start"],
        "direct": ["ws://192.168.1.20:49152/v1/link"], "serverTime": "2026-12-04T10:00:00.000Z",
        "features": ["resume"], "session": session, "resumed": resumed,
    });
    if let Some(n) = n {
        hello["n"] = json!(n);
    }
    hello
}

fn auth(resume: Option<(&str, u64)>) -> Value {
    let mut auth = json!({"type": "auth", "device": "dev_phone_fixture", "sig": "<the Ed25519 signature over h>",
        "features": ["resume"]});
    if let Some((session, n)) = resume {
        auth["resume"] = json!({"session": session, "n": n});
    }
    auth
}

fn message(value: Value) -> Message {
    serde_json::from_value(value).expect("a link message")
}

/// One step: who sends what on which link, and whether the other side gets it.
fn step(link: u8, from: &str, doc: Value) -> Value {
    json!({"link": link, "from": from, "message": doc})
}

fn fixture() -> Value {
    let (mut computer, mut phone) = (Core::new(true), Core::new(true));
    let mut steps = Vec::new();
    // Link 1.
    steps.push(step(1, "phone", auth(None)));
    steps.push(step(1, "computer", hello(SESSION, false, None)));
    let watch = phone.number(&message(json!({"type": "watch", "threadId": THREAD, "after": 4})));
    computer.receive(watch.clone());
    steps.push(step(1, "phone", watch));
    let control = computer.number(&message(
        json!({"type": "control", "threadId": THREAD, "enabled": true}),
    ));
    phone.receive(control.clone());
    steps.push(step(1, "computer", control));
    let events = computer.number(&message(json!({"type": "events", "threadId": THREAD,
        "events": [{"seq": 5, "version": 1, "at": 1796400000000_i64, "event_json": "{\"kind\":\"user\"}"}]})));
    phone.receive(events.clone());
    steps.push(step(1, "computer", events));
    let ack = computer.ack().expect("an ack after 250 ms");
    phone.receive(ack.clone());
    steps.push(step(1, "computer", ack));
    let ack = phone.ack().expect("the phone's ack");
    computer.receive(ack.clone());
    steps.push(step(1, "phone", ack));
    let command = phone.number(&message(json!({"type": "command", "id": COMMAND, "threadId": THREAD,
        "action": {"kind": "send", "text": "Run the tests."}})));
    computer.receive(command.clone());
    steps.push(step(1, "phone", command));
    let claimed = computer.number(&message(
        json!({"type": "command.state", "id": COMMAND, "state": "claimed"}),
    ));
    phone.receive(claimed.clone());
    steps.push(step(1, "computer", claimed));
    // Sent, then lost in the drop: the phone never processes it.
    let lost = computer.number(&message(json!({"type": "events", "threadId": THREAD,
        "events": [{"seq": 6, "version": 1, "at": 1796400001000_i64, "event_json": "{\"kind\":\"turnStart\"}"}]})));
    steps.push(json!({"link": 1, "from": "computer", "message": lost, "lost": true}));
    let unwatch = phone.number(&message(json!({"type": "watch", "threadId": OTHER_THREAD, "after": 0})));
    steps.push(json!({"link": 1, "from": "phone", "message": unwatch.clone(), "lost": true}));
    steps.push(json!({"link": 1, "drop": true,
        "note": "Unacked: the computer's 3 and 4 (the phone processed 3), the phone's 2 and 3 (the computer processed 2)."}));
    // Link 2: the phone resumes after processing the computer's 3; the computer processed the phone's 2.
    steps.push(step(2, "phone", auth(Some((SESSION, phone.processed())))));
    steps.push(step(2, "computer", hello(SESSION, true, Some(computer.processed()))));
    for replayed in computer.replay_after(phone.processed()).expect("the buffer holds it") {
        phone.receive(replayed.clone());
        steps.push(json!({"link": 2, "from": "computer", "message": replayed, "replay": true}));
    }
    for replayed in phone.replay_after(computer.processed()).expect("the buffer holds it") {
        computer.receive(replayed.clone());
        steps.push(json!({"link": 2, "from": "phone", "message": replayed, "replay": true}));
    }
    let completed = computer.number(&message(
        json!({"type": "command.state", "id": COMMAND, "state": "completed"}),
    ));
    phone.receive(completed.clone());
    steps.push(step(2, "computer", completed));
    let ack = computer.ack().expect("an ack after 250 ms");
    phone.receive(ack.clone());
    steps.push(step(2, "computer", ack));
    let ack = phone.ack().expect("the phone's ack");
    computer.receive(ack.clone());
    steps.push(step(2, "phone", ack));
    // Link 3: a resume the computer can no longer keep (its 120 s ran out): a new session, numbered from 1.
    steps.push(step(3, "phone", auth(Some(("expired-session", phone.processed())))));
    steps.push(step(3, "computer", hello(NEW_SESSION, false, None)));
    let (mut computer, mut phone) = (Core::new(true), Core::new(true));
    let watch = phone.number(&message(json!({"type": "watch", "threadId": THREAD, "after": 6})));
    computer.receive(watch.clone());
    steps.push(step(3, "phone", watch));
    let control = computer.number(&message(
        json!({"type": "control", "threadId": THREAD, "enabled": true}),
    ));
    steps.push(step(3, "computer", control));
    json!({
        "description": "Device link v1 resume fixture: the plaintext JSON messages, before Noise. `lost` messages were sent but never arrived; `drop` ends a link; `replay` marks a message re-sent after a resume. auth's sig is a placeholder. Session ids are fixed here; the computer makes random ones. Made by crates/nexus-link/tests/resume_fixture.rs.",
        "steps": steps,
    })
}

#[test]
fn the_shared_resume_fixture_is_the_one_this_code_makes() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/kit/src/link/resume-v1.fixture.json");
    let made = format!("{}\n", serde_json::to_string_pretty(&fixture()).expect("json"));
    if std::env::var_os("NEXUS_LINK_WRITE_FIXTURE").is_some_and(|value| value == "1") {
        std::fs::write(&path, &made).expect("write");
    }
    let committed = std::fs::read_to_string(&path).expect("the committed fixture");
    assert_eq!(committed, made, "run with NEXUS_LINK_WRITE_FIXTURE=1 to write it again");
}

struct Phone {
    to_computer: mpsc::Sender<Value>,
    from_computer: mpsc::Receiver<Out>,
}

fn link() -> (Link, Phone) {
    let (to_computer, inbox) = mpsc::channel(256);
    let (outbox, from_computer) = mpsc::channel(256);
    (
        Link { inbox, outbox },
        Phone {
            to_computer,
            from_computer,
        },
    )
}

/// The computer's next document, past acks and anything else the test does not wait for.
async fn next(phone: &mut Phone) -> Value {
    match tokio::time::timeout(Duration::from_secs(5), phone.from_computer.recv()).await {
        Ok(Some(Out::Doc(doc))) => doc,
        other => panic!("a document from the computer: {other:?}"),
    }
}

/// Session ids are random on the computer: the fixture's stand for the ones it made.
fn same(mut got: Value, mut want: Value) {
    for doc in [&mut got, &mut want] {
        if doc["type"] == "hello" {
            doc["session"] = json!("<session>");
        }
    }
    assert_eq!(got, want);
}

/// Replays the fixture against the computer's sessions: the phone's messages go in, the app's go out at their steps,
/// and every document the computer sends must be the fixture's.
#[tokio::test]
async fn the_computer_replays_the_fixture() {
    let fixture = fixture();
    let sessions = Arc::new(Sessions::default());
    let hello_base = Hello {
        name: "Fixture Mac".into(),
        generation: 7,
        capabilities: vec!["start".into()],
        direct: vec!["ws://192.168.1.20:49152/v1/link".into()],
        server_time: "2026-12-04T10:00:00.000Z".into(),
        ..Hello::default()
    };
    let mut app = None;
    let mut session = String::new();
    let mut phone: Option<Phone> = None;
    for step in fixture["steps"].as_array().expect("steps") {
        if step["drop"] == true {
            phone = None;
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        }
        let doc = step["message"].clone();
        let lost = step["lost"] == true;
        match (step["from"].as_str(), doc["type"].as_str()) {
            (Some("phone"), Some("auth")) => {
                let (new_link, new_phone) = link();
                let mut auth: Auth = serde_json::from_value(doc.clone()).expect("auth");
                if let Some(resume) = &mut auth.resume
                    && resume.session == SESSION
                {
                    resume.session = session.clone();
                }
                assert!(auth.features.iter().any(|feature| feature == RESUME));
                let accepted = Accepted {
                    device: auth.device.clone(),
                    auth,
                    link: new_link,
                };
                if let Some(started) = sessions.attach(accepted, hello_base.clone()) {
                    session = started.session.clone();
                    app = Some(started);
                }
                phone = Some(new_phone);
            }
            (Some("phone"), _) if lost => {}
            (Some("phone"), _) => {
                let link = phone.as_mut().expect("a link");
                link.to_computer.send(doc.clone()).await.expect("send");
                if doc["type"] != "ack" {
                    let app = app.as_mut().expect("an app");
                    let got = tokio::time::timeout(Duration::from_secs(5), app.inbox.recv())
                        .await
                        .expect("in time");
                    let mut want = doc.clone();
                    want.as_object_mut().expect("object").remove("n");
                    assert_eq!(
                        got.map(|message| serde_json::to_value(message).expect("json")),
                        Some(want)
                    );
                }
            }
            (Some("computer"), Some("hello" | "ack")) => {
                same(next(phone.as_mut().expect("a link")).await, doc);
            }
            (Some("computer"), _) if step["replay"] == true => {
                same(next(phone.as_mut().expect("a link")).await, doc);
            }
            (Some("computer"), _) => {
                let mut sent = doc.clone();
                sent.as_object_mut().expect("object").remove("n");
                let app = app.as_ref().expect("an app");
                assert!(app.outbox.send(serde_json::from_value(sent).expect("message")).await);
                if !lost {
                    same(next(phone.as_mut().expect("a link")).await, doc);
                }
            }
            other => panic!("a step: {other:?}"),
        }
    }
}
