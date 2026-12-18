use super::{codex, lines, running, steer, user, written};
use crate::codex::{Driver, steer_echoes::MAX_STEERS};
use crate::driver::{InputOrigin, Out, Protocol, QueuedTurn, Say};
use serde_json::{Value, json};

fn named_turn() -> Driver {
    let mut driver = codex(false);
    running(&mut driver);
    let start = written(&driver.say(user("initial prompt")));
    lines(&mut driver, &[named(&start[0], "turn_1")]);
    driver
}

fn named(start: &Value, turn: &str) -> Value {
    json!({"id":start["id"],"result":{"turn":{"id":turn}}})
}

fn linked() -> Say {
    Say::LinkedSteer {
        text: "child result".into(),
        seq: 51,
        setup_authority: None,
    }
}

fn notice(text: &str) -> Say {
    Say::Steer {
        text: text.into(),
        images: vec![],
        person: false,
        setup_authority: None,
    }
}

fn send(driver: &mut Driver, say: Say, seq: Option<i64>) -> Value {
    written(&driver.say_with_seq(say, seq)).remove(0)
}

fn accepted(request: &Value) -> Value {
    json!({"id":request["id"],"result":{"turnId":"turn_1"}})
}

fn echo(request: &Value) -> Value {
    json!({"method":"item/completed","params":{
        "threadId":"thr_1","turnId":"turn_1",
        "item":{"type":"userMessage","id":format!("item-{}", request["id"]),
            "clientId":request["params"]["clientUserMessageId"],
            "content":request["params"]["input"]}
    }})
}

fn untagged_echo(request: &Value) -> Value {
    let mut message = echo(request);
    message["params"]["item"]
        .as_object_mut()
        .expect("echo fixture should contain a user message item object")
        .remove("clientId");
    message
}

fn completed() -> Value {
    json!({"method":"turn/completed","params":{"turn":{"id":"turn_1","status":"completed"}}})
}

fn confirmed(origin: InputOrigin) -> Out {
    Out::InputConfirmed { origins: vec![origin] }
}

#[test]
fn same_text_person_and_notice_confirm_their_own_origins_once_in_either_order() {
    let mut driver = named_turn();
    let person = send(&mut driver, steer("same text"), Some(42));
    let notice = send(&mut driver, notice("same text"), None);
    assert_ne!(
        person["params"]["clientUserMessageId"],
        notice["params"]["clientUserMessageId"]
    );

    assert!(lines(&mut driver, &[accepted(&notice)]).is_empty());
    assert_eq!(
        lines(&mut driver, &[echo(&person), echo(&person)]),
        [confirmed(InputOrigin::Message(42))]
    );
    assert_eq!(
        lines(
            &mut driver,
            &[echo(&notice), echo(&notice), accepted(&person), echo(&person)]
        ),
        [confirmed(InputOrigin::Notice("same text".into()))]
    );
}

#[test]
fn a_linked_follow_up_confirms_its_message_before_a_notice_with_the_same_text() {
    let mut driver = named_turn();
    let linked = send(&mut driver, notice("same text"), Some(42));
    let system_notice = send(&mut driver, notice("same text"), None);

    assert_eq!(
        lines(&mut driver, &[echo(&linked)]),
        [confirmed(InputOrigin::Message(42))]
    );
    assert_eq!(
        lines(&mut driver, &[echo(&system_notice)]),
        [confirmed(InputOrigin::Notice("same text".into()))]
    );
}

#[test]
fn linked_acceptance_precedes_delivery_in_either_wire_order() {
    for echo_first in [false, true] {
        let mut driver = named_turn();
        let linked = send(&mut driver, linked(), Some(51));
        let mut input = [accepted(&linked), echo(&linked)];
        if echo_first {
            input.swap(0, 1);
        }
        assert_eq!(
            lines(&mut driver, &input),
            [
                Out::LinkedSteer { seq: 51, taken: true },
                confirmed(InputOrigin::Message(51))
            ]
        );
        assert!(lines(&mut driver, &[echo(&linked), accepted(&linked)]).is_empty());
    }
}

#[test]
fn an_echo_confirms_before_turn_completion_even_when_its_reply_comes_later() {
    for refused in [false, true] {
        let mut driver = named_turn();
        let request = send(&mut driver, steer("finish now"), Some(42));
        let reply = if refused {
            json!({"id":request["id"],"error":{"message":"no active turn to steer"}})
        } else {
            accepted(&request)
        };
        let out = lines(&mut driver, &[echo(&request), completed(), reply]);
        assert!(matches!(
            out.as_slice(),
            [receipt, Out::Result { .. }] if *receipt == confirmed(InputOrigin::Message(42))
        ));
    }
}

#[test]
fn refusal_before_delivery_discards_the_tag_and_uses_the_existing_retry() {
    let mut driver = named_turn();
    let request = send(&mut driver, steer("retry me"), Some(42));
    assert_eq!(
        lines(
            &mut driver,
            &[
                json!({"id":request["id"],"error":{"message":"no active turn to steer"}}),
                echo(&request)
            ]
        ),
        [Out::TurnQueued(QueuedTurn::DriverInput(None))]
    );
    let next = written(&lines(&mut driver, &[completed()]));
    assert_eq!(next[0]["method"], "turn/start");
    assert_eq!(next[0]["params"]["input"][0]["text"], "retry me");
}

#[test]
fn exact_receipts_require_the_current_thread_turn_and_known_tag() {
    let mut driver = named_turn();
    let request = send(&mut driver, steer("scope me"), Some(42));
    assert!(lines(&mut driver, &[accepted(&request)]).is_empty());
    let message = echo(&request);
    let mut wrong_thread = message.clone();
    wrong_thread["params"]["threadId"] = json!("another_thread");
    let mut wrong_turn = message.clone();
    wrong_turn["params"]["turnId"] = json!("previous_turn");
    let mut unknown_tag = message.clone();
    unknown_tag["params"]["item"]["clientId"] = json!("00000000-0000-0000-0000-000000000000");
    let mut malformed_tag = message.clone();
    malformed_tag["params"]["item"]["clientId"] = json!(42);
    assert!(lines(&mut driver, &[wrong_thread, wrong_turn, unknown_tag, malformed_tag]).is_empty());
    assert_eq!(lines(&mut driver, &[message]), [confirmed(InputOrigin::Message(42))]);
}

#[test]
fn wrong_or_missing_reply_turn_defers_a_follow_up_and_refuses_a_linked_steer() {
    for result in [json!({"turnId":"another_turn"}), json!({})] {
        let mut driver = named_turn();
        let person = send(&mut driver, steer("retry me"), Some(42));
        let linked = send(&mut driver, linked(), Some(51));
        assert_eq!(
            lines(
                &mut driver,
                &[
                    json!({"id":person["id"],"result":result}),
                    json!({"id":linked["id"],"result":result}),
                    echo(&person),
                    echo(&linked),
                ]
            ),
            [
                Out::TurnQueued(QueuedTurn::DriverInput(None)),
                Out::LinkedSteer { seq: 51, taken: false }
            ]
        );
    }
}

#[test]
fn valid_replies_after_the_turn_ends_cannot_confirm_or_retry_delivery() {
    let mut driver = named_turn();
    let request = send(&mut driver, steer("turn one"), Some(42));
    let linked = send(&mut driver, linked(), Some(51));
    lines(&mut driver, &[completed()]);
    assert_eq!(
        lines(&mut driver, &[accepted(&request), accepted(&linked)]),
        [Out::LinkedSteer { seq: 51, taken: false }]
    );
    let start = written(&driver.say(user("turn two")));
    lines(&mut driver, &[named(&start[0], "turn_2")]);
    let mut late = echo(&request);
    late["params"]["turnId"] = json!("turn_2");
    assert!(lines(&mut driver, &[late]).is_empty());
}

#[test]
fn queued_steers_defer_when_completion_arrives_before_the_turn_name() {
    let mut driver = codex(false);
    running(&mut driver);
    let start = written(&driver.say(user("initial prompt")));
    assert!(driver.say_with_seq(steer("next turn"), Some(42)).is_empty());
    assert!(driver.say(linked()).is_empty());
    assert!(lines(&mut driver, &[completed()]).is_empty());
    let out = lines(&mut driver, &[named(&start[0], "turn_1")]);
    assert!(matches!(
        out.as_slice(),
        [
            Out::Cursor(_),
            Out::TurnQueued(QueuedTurn::DriverInput(None)),
            Out::LinkedSteer { seq: 51, taken: false },
            Out::Result { .. },
            Out::Reply(_)
        ]
    ));
    let next = &written(&out)[0];
    assert_eq!(next["method"], "turn/start");
    assert_eq!(next["params"]["input"][0]["text"], "next turn");
}

#[test]
fn a_full_ledger_keeps_outstanding_tags_and_still_sends_denials() {
    let mut driver = named_turn();
    let first = send(&mut driver, steer("use docs instead"), Some(42));
    for _ in 1..MAX_STEERS {
        let notice = send(&mut driver, notice("legacy notice"), None);
        assert_eq!(
            lines(&mut driver, &[accepted(&notice), untagged_echo(&notice)]),
            [Out::Taken {
                texts: vec!["legacy notice".into()]
            }]
        );
    }
    assert_eq!(
        driver.say_with_seq(steer("overflow"), Some(43)),
        [Out::TurnQueued(QueuedTurn::DriverInput(None))]
    );
    let linked = Say::LinkedSteer {
        text: "linked overflow".into(),
        seq: 44,
        setup_authority: None,
    };
    assert_eq!(driver.say(linked), [Out::LinkedSteer { seq: 44, taken: false }]);

    lines(
        &mut driver,
        &[json!({"method":"item/fileChange/requestApproval","id":5,
        "params":{"itemId":"edit","reason":"Write notes"}})],
    );
    let replies = written(&driver.say(Say::Deny {
        request_id: "edit#5".into(),
        message: Some("use docs instead".into()),
    }));
    assert_eq!(replies[0]["result"]["decision"], "decline");
    assert_eq!(replies[1]["method"], "turn/steer");
    assert_eq!(replies[1]["params"]["input"], first["params"]["input"]);
    assert!(replies[1]["params"]["clientUserMessageId"].is_string());
    assert_ne!(
        replies[1]["params"]["clientUserMessageId"],
        first["params"]["clientUserMessageId"]
    );
    assert!(lines(&mut driver, &[echo(&replies[1])]).is_empty());
    assert_eq!(
        lines(&mut driver, &[echo(&first)]),
        [confirmed(InputOrigin::Message(42))]
    );
    let next = written(&lines(&mut driver, &[completed()]));
    assert_eq!(next[0]["params"]["input"][0]["text"], "overflow");
}
