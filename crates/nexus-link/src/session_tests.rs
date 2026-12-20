use super::*;
use crate::message::{Auth, Resume, Watch};
use serde_json::json;

fn unwatch(thread: &str) -> Message {
    Message::Unwatch {
        thread_id: thread.into(),
    }
}

#[test]
fn numbers_acks_duplicates_and_gaps() {
    let mut core = Core::new(true);
    let one = core.number(&unwatch("a"));
    assert_eq!(one["n"], 1);
    assert_eq!(
        core.number(&Message::Ping { t: 1 }).get("n"),
        None,
        "pings are not numbered"
    );
    assert_eq!(core.number(&unwatch("b"))["n"], 2);
    assert_eq!(core.replay_after(0).map(|docs| docs.len()), Some(2));
    core.acked(1);
    assert_eq!(core.replay_after(0), None, "the buffer no longer holds message 1");
    assert_eq!(core.replay_after(1).map(|docs| docs.len()), Some(1));
    assert_eq!(
        core.replay_after(3),
        None,
        "the phone cannot have processed what was never sent"
    );

    let watch = json!({"type": "watch", "threadId": "t", "n": 1});
    assert!(matches!(
        core.receive(watch.clone()),
        Incoming::Deliver(Message::Watch(_))
    ));
    assert_eq!(core.receive(watch), Incoming::Duplicate);
    assert_eq!(
        core.receive(json!({"type": "unwatch", "threadId": "t", "n": 3})),
        Incoming::Gap
    );
    assert_eq!(core.receive(json!({"type": "someday", "n": 2})), Incoming::Ignore);
    assert_eq!(core.processed(), 2, "an unknown type still takes its number");
    assert_eq!(core.ack(), Some(json!({"type": "ack", "n": 2})));
    assert_eq!(core.ack(), None, "nothing owed");
}

#[test]
fn a_full_buffer_stops_resuming_and_keeps_running() {
    let mut core = Core::new(true);
    for _ in 0..=BUFFER_MESSAGES {
        core.number(&unwatch("a"));
    }
    assert!(!core.resumable());
    assert_eq!(core.number(&unwatch("a"))["n"], BUFFER_MESSAGES as u64 + 2);
}

#[test]
fn without_the_feature_nothing_is_numbered() {
    let mut core = Core::new(false);
    assert_eq!(core.number(&unwatch("a")).get("n"), None);
    assert!(matches!(
        core.receive(json!({"type": "unwatch", "threadId": "t"})),
        Incoming::Deliver(_)
    ));
    assert_eq!(core.ack(), None);
}

/// A link made of channels: what the computer sends, and a way to send it the phone's documents.
fn fake_link() -> (Link, mpsc::Sender<Value>, mpsc::Receiver<Out>) {
    let (to_computer, inbox) = mpsc::channel(256);
    let (outbox, from_computer) = mpsc::channel(256);
    (Link { inbox, outbox }, to_computer, from_computer)
}

fn accepted(link: Link, resume: Option<Resume>, features: bool) -> Accepted {
    Accepted {
        device: "dev_phone".into(),
        auth: Auth {
            device: "dev_phone".into(),
            features: if features { vec![RESUME.into()] } else { Vec::new() },
            resume,
            ..Auth::default()
        },
        link,
    }
}

async fn out(rx: &mut mpsc::Receiver<Out>) -> Out {
    tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("in time")
        .expect("the link is up")
}

async fn doc(rx: &mut mpsc::Receiver<Out>) -> Value {
    match out(rx).await {
        Out::Doc(doc) => doc,
        other => panic!("a document: {other:?}"),
    }
}

#[tokio::test]
async fn a_dropped_link_resumes_with_both_replays_and_the_watch_goes_on() {
    let sessions = Arc::new(Sessions::default());
    let (link, phone, mut computer) = fake_link();
    let mut app = sessions
        .attach(accepted(link, None, true), Hello::default())
        .expect("a new session");
    let hello = doc(&mut computer).await;
    assert_eq!(
        (hello["type"].clone(), hello["resumed"].clone()),
        (json!("hello"), json!(false))
    );
    assert_eq!(hello["session"], json!(app.session));
    assert_eq!(hello["features"], json!(["resume"]));

    phone
        .send(json!({"type": "watch", "threadId": "t", "after": 3, "n": 1}))
        .await
        .expect("send");
    assert_eq!(
        app.inbox.recv().await,
        Some(Message::Watch(Watch {
            thread_id: "t".into(),
            after: Some(3)
        }))
    );
    assert!(app.outbox.send(unwatch("one")).await);
    assert_eq!(doc(&mut computer).await["n"], 1);
    // The ack for the phone's message, 250 ms after it.
    assert_eq!(doc(&mut computer).await, json!({"type": "ack", "n": 1}));

    // The link drops with message 1 unacked by the phone; the app goes on sending.
    drop(phone);
    drop(computer);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(app.outbox.send(unwatch("two")).await);

    let (link, phone, mut computer) = fake_link();
    let asked = Resume {
        session: app.session.clone(),
        n: 0,
    };
    assert!(
        sessions
            .attach(accepted(link, Some(asked), true), Hello::default())
            .is_none(),
        "the link joins the kept session"
    );
    let hello = doc(&mut computer).await;
    assert_eq!((hello["resumed"].clone(), hello["n"].clone()), (json!(true), json!(1)));
    assert_eq!(doc(&mut computer).await["n"], 1, "replay");
    assert_eq!(doc(&mut computer).await["n"], 2, "replay");
    // The phone replays message 1 (a duplicate) and goes on with 2.
    phone
        .send(json!({"type": "watch", "threadId": "t", "after": 3, "n": 1}))
        .await
        .expect("send");
    phone
        .send(json!({"type": "unwatch", "threadId": "t", "n": 2}))
        .await
        .expect("send");
    assert_eq!(app.inbox.recv().await, Some(unwatch("t")), "only the new message");
    assert!(app.outbox.send(unwatch("three")).await);
    assert_eq!(doc(&mut computer).await["n"], 3, "numbering goes on");
}

#[tokio::test]
async fn a_resume_that_cannot_be_kept_starts_a_new_session() {
    let sessions = Arc::new(Sessions::default());
    let (link, _phone, mut computer) = fake_link();
    let asked = Resume {
        session: "gone".into(),
        n: 4,
    };
    let app = sessions
        .attach(accepted(link, Some(asked), true), Hello::default())
        .expect("a new session");
    let hello = doc(&mut computer).await;
    assert_eq!(hello["resumed"], json!(false));
    assert_ne!(hello["session"], json!("gone"));
    assert_eq!(hello["session"], json!(app.session));
}

#[tokio::test]
async fn a_phone_without_the_feature_gets_todays_link() {
    let sessions = Arc::new(Sessions::default());
    let (link, phone, mut computer) = fake_link();
    let mut app = sessions
        .attach(accepted(link, None, false), Hello::default())
        .expect("a session");
    let hello = doc(&mut computer).await;
    assert_eq!(hello.get("session"), None);
    assert_eq!(hello.get("features"), None);
    assert!(app.outbox.send(unwatch("one")).await);
    assert_eq!(doc(&mut computer).await.get("n"), None);
    drop(phone);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), app.inbox.recv())
            .await
            .expect("in time"),
        None,
        "the session ends with its link"
    );
    assert!(sessions.is_empty());
}

#[tokio::test]
async fn an_intentional_close_says_bye_with_its_code() {
    let sessions = Arc::new(Sessions::default());
    let (link, phone, mut computer) = fake_link();
    let app = sessions
        .attach(accepted(link, None, true), Hello::default())
        .expect("a session");
    doc(&mut computer).await;
    phone
        .send(json!({"type": "unwatch", "threadId": "t", "n": 1}))
        .await
        .expect("send");
    tokio::time::sleep(Duration::from_millis(20)).await;
    app.outbox.close(Bye::RemoteControlOff);
    assert_eq!(
        doc(&mut computer).await,
        json!({"type": "ack", "n": 1}),
        "an owed ack first"
    );
    assert_eq!(
        doc(&mut computer).await,
        json!({"type": "bye", "reason": "remote_control_off"})
    );
    assert_eq!(
        out(&mut computer).await,
        Out::Close {
            code: 4003,
            reason: "remote_control_off".into()
        }
    );
}

#[tokio::test]
async fn a_gap_closes_the_link_for_a_resume() {
    let sessions = Arc::new(Sessions::default());
    let (link, phone, mut computer) = fake_link();
    let _app = sessions
        .attach(accepted(link, None, true), Hello::default())
        .expect("a session");
    doc(&mut computer).await;
    phone
        .send(json!({"type": "unwatch", "threadId": "t", "n": 2}))
        .await
        .expect("send");
    assert_eq!(
        out(&mut computer).await,
        Out::Close {
            code: 4000,
            reason: "protocol".into()
        }
    );
    assert_eq!(sessions.len(), 1, "kept for a resume");
}

#[tokio::test]
async fn a_phone_keeps_at_most_four_sessions() {
    let sessions = Arc::new(Sessions::default());
    let mut links = Vec::new();
    for _ in 0..PER_PHONE + 1 {
        let (link, phone, computer) = fake_link();
        let app = sessions
            .attach(accepted(link, None, true), Hello::default())
            .expect("a session");
        links.push((phone, computer, app));
    }
    let (_, computer, _) = &mut links[0];
    doc(computer).await;
    assert_eq!(
        doc(computer).await,
        json!({"type": "bye", "reason": "replaced"}),
        "the oldest goes"
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(sessions.len(), PER_PHONE);
}

/// Through a drop the app's sends wait instead of filling the buffer: after the resume every message arrives, numbered
/// in order, and the session stays resumable.
#[tokio::test]
async fn sends_wait_through_a_drop_and_arrive_after_the_resume() {
    let sessions = Arc::new(Sessions::default());
    let (link, phone, mut computer) = fake_link();
    let app = sessions
        .attach(accepted(link, None, true), Hello::default())
        .expect("a session");
    doc(&mut computer).await;
    drop(phone);
    drop(computer);
    tokio::time::sleep(Duration::from_millis(50)).await;
    const MANY: usize = BUFFER_MESSAGES + 200;
    let outbox = app.outbox.clone();
    let sending = nexus_task::spawn(async move {
        for _ in 0..MANY {
            assert!(outbox.send(unwatch("t")).await, "the session waits for its phone");
        }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!sending.is_finished(), "more than the queue holds: the sender waits");
    let (link, _phone, mut computer) = fake_link();
    let asked = Resume {
        session: app.session.clone(),
        n: 0,
    };
    assert!(
        sessions
            .attach(accepted(link, Some(asked), true), Hello::default())
            .is_none(),
        "the session was kept, still resumable"
    );
    assert_eq!(doc(&mut computer).await["resumed"], json!(true));
    for n in 1..=MANY as u64 {
        assert_eq!(doc(&mut computer).await["n"], n);
    }
    sending.await.expect("every send went through");
}
