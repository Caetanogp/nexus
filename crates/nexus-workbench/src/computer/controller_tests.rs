use super::*;
use tokio::sync::mpsc;

/// A link whose inbox yields `docs`, then stays open (`open`) or closes.
fn link_with(docs: Vec<Value>, open: bool) -> (Link, Option<mpsc::Sender<Value>>) {
    let (inbound, inbox) = mpsc::channel(16);
    let (outbox, _outbound) = mpsc::channel(16);
    for doc in docs {
        inbound.try_send(doc).expect("room");
    }
    (Link { inbox, outbox }, open.then_some(inbound))
}

fn refused(message: &str) -> Value {
    serde_json::to_value(Outcome::Refused {
        code: "unavailable".into(),
        message: message.into(),
    })
    .expect("outcome")
}

fn reply_to(id: &str, result: Value) -> Value {
    json!({"type": "reply", "id": id, "reply": {
        "version": 1, "kind": "computerReply", "computerId": "c1", "requestId": id,
        "recipientDeviceId": "me", "result": result,
    }})
}

fn pick_reply(id: &str) -> impl FnMut(Message) -> Option<std::result::Result<Value, String>> + '_ {
    move |message| match message {
        Message::Reply { id: got, reply } if got == id => Some(Ok(reply)),
        _ => None,
    }
}

#[tokio::test]
async fn the_answer_is_the_reply_to_this_request_past_others() {
    let (mut link, _open) = link_with(
        vec![
            json!({"type": "ping", "t": 1}),
            reply_to("other", refused("not this one")),
            reply_to("r1", refused("busy")),
        ],
        true,
    );
    let reply = answer(&mut link, pick_reply("r1"))
        .await
        .expect("in time")
        .expect("reply");
    let outcome = reply_outcome(&reply, "c1", "r1", "me").expect("verified");
    assert!(matches!(outcome, Outcome::Refused { message, .. } if message == "busy"));
}

#[tokio::test]
async fn a_bye_or_a_closed_link_ends_the_wait_with_why() {
    let (mut link, _open) = link_with(vec![json!({"type": "bye", "reason": "remote_control_off"})], true);
    let error = answer(&mut link, pick_reply("r1"))
        .await
        .expect("in time")
        .expect_err("bye");
    assert_eq!(error, "Remote control is off on the other computer.");

    let (mut link, _closed) = link_with(Vec::new(), false);
    let error = answer(&mut link, pick_reply("r1"))
        .await
        .expect("in time")
        .expect_err("closed");
    assert_eq!(error, DROPPED);
}

#[test]
fn a_reply_must_name_this_request_computer_and_device_where_it_names_them() {
    let full = reply_to("r1", refused("no"))["reply"].clone();
    assert!(reply_outcome(&full, "c1", "r1", "me").is_ok());
    // A refusal sent before the request could be read names only what it read.
    let short = json!({"version": 1, "kind": "computerReply", "requestId": "r1", "result": refused("unreadable")});
    assert!(reply_outcome(&short, "c1", "r1", "me").is_ok());
    for (computer, id, me) in [("c2", "r1", "me"), ("c1", "r2", "me"), ("c1", "r1", "someone-else")] {
        assert!(reply_outcome(&full, computer, id, me).is_err(), "{computer} {id} {me}");
    }
    let mut wrong_kind = full.clone();
    wrong_kind["kind"] = json!("computerRequest");
    assert!(reply_outcome(&wrong_kind, "c1", "r1", "me").is_err());
}
