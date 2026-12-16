use super::*;

fn image_prompt(text: &str) -> Say {
    Say::User {
        text: text.into(),
        images: vec![Image {
            media_type: "image/png".into(),
            data: "AA==".into(),
            name: None,
        }],
    }
}

#[test]
fn missing_or_unsupported_image_capability_rejects_the_entire_prompt() {
    for capabilities in [
        json!({}),
        json!({"promptCapabilities": {}}),
        json!({"promptCapabilities": {"image": false}}),
        json!({"promptCapabilities": {"image": "true"}}),
    ] {
        let mut peer = driver(false);
        peer.open();
        assert!(peer.say(image_prompt("must stay local")).is_empty());
        assert!(matches!(peer.say(user("queued text")).as_slice(), [Out::TurnQueued(_)]));
        response(
            &mut peer,
            1,
            json!({"protocolVersion": 1, "agentCapabilities": capabilities}),
        );

        let opened = response(&mut peer, 2, json!({"sessionId": "sample"}));
        assert!(opened.iter().any(|out| matches!(out, Out::Init { .. })));
        let results: Vec<_> = opened.iter().filter(|out| matches!(out, Out::Result { .. })).collect();
        assert!(
            matches!(results.as_slice(), [Out::Result { error: Some(text), interrupted: false, .. }]
            if text.contains("does not support images") && text.contains("Remove the image"))
        );
        let replies = sent(&opened);
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0]["id"], 3);
        assert_eq!(
            replies[0]["params"]["prompt"],
            json!([{"type": "text", "text": "queued text"}])
        );
        let ended = response(&mut peer, 3, json!({"stopReason": "end_turn"}));
        assert!(sent(&ended).is_empty());
        assert!(ended.iter().any(|out| matches!(out, Out::Result { error: None, .. })));
        assert_eq!(methods(&peer.say(user("later"))), ["session/prompt"]);
    }
}

#[test]
fn unsupported_images_queued_mid_turn_each_end_once_before_the_next_prompt() {
    let mut peer = driver(false);
    peer.open();
    response(&mut peer, 1, json!({"protocolVersion": 1}));
    response(&mut peer, 2, json!({"sessionId": "sample"}));

    peer.say(user("first"));
    assert!(matches!(
        peer.say(image_prompt("first image")).as_slice(),
        [Out::TurnQueued(_)]
    ));
    assert!(matches!(
        peer.say(image_prompt("second image")).as_slice(),
        [Out::TurnQueued(_)]
    ));
    assert!(matches!(peer.say(user("next text")).as_slice(), [Out::TurnQueued(_)]));
    let out = response(&mut peer, 3, json!({"stopReason": "end_turn"}));
    let results: Vec<_> = out.iter().filter(|out| matches!(out, Out::Result { .. })).collect();
    assert!(matches!(results.as_slice(), [
        Out::Result { error: None, .. },
        Out::Result { error: Some(first), .. },
        Out::Result { error: Some(second), .. },
    ] if first == second && first.contains("does not support images")));
    let replies = sent(&out);
    assert_eq!(replies.len(), 1);
    assert_eq!(
        replies[0]["params"]["prompt"],
        json!([{"type": "text", "text": "next text"}])
    );
    let ended = response(&mut peer, 4, json!({"stopReason": "end_turn"}));
    assert_eq!(ended.iter().filter(|out| matches!(out, Out::Result { .. })).count(), 1);
    assert!(sent(&ended).is_empty());
}

#[test]
fn advertised_image_support_sends_image_and_text_on_a_resumed_session() {
    let mut peer = driver(true);
    peer.open();
    let opened = response(
        &mut peer,
        1,
        json!({
            "protocolVersion": 1,
            "agentCapabilities": {"loadSession": true, "promptCapabilities": {"image": true}}
        }),
    );
    assert_eq!(methods(&opened), ["session/load"]);
    response(&mut peer, 2, json!({}));

    let out = peer.say(image_prompt("describe this"));
    assert_eq!(methods(&out), ["session/prompt"]);
    let replies = sent(&out);
    assert_eq!(replies[0]["params"]["sessionId"], "saved");
    assert_eq!(
        replies[0]["params"]["prompt"],
        json!([
            {"type": "image", "mimeType": "image/png", "data": "AA=="},
            {"type": "text", "text": "describe this"}
        ])
    );
    let ended = response(&mut peer, 3, json!({"stopReason": "end_turn"}));
    assert!(ended.iter().any(|out| matches!(out, Out::Result { error: None, .. })));
}
