use super::*;

mod replacement;

fn in_turn() -> Driver {
    let mut peer = driver(false);
    peer.open();
    response(&mut peer, 1, json!({"protocolVersion": 1}));
    response(&mut peer, 2, json!({"sessionId": "sample"}));
    peer.say(user("first"));
    peer
}

fn options() -> Value {
    json!([choice("yes", "allow_once"), choice("no", "reject_once")])
}

fn ask(id: Value, call: Value) -> Value {
    json!({
        "jsonrpc": "2.0", "id": id, "method": "session/request_permission",
        "params": {"sessionId": "sample", "toolCall": call, "options": options()},
    })
}

fn tool(id: &str) -> Value {
    json!({"toolCallId": id, "kind": "read", "title": "Read sample", "status": "pending"})
}

fn update(peer: &mut Driver, update: Value) -> Vec<Out> {
    frame(
        peer,
        json!({
            "jsonrpc": "2.0", "method": "session/update",
            "params": {"sessionId": "sample", "update": update},
        }),
    )
}

#[test]
fn conflicting_edit_snapshots_cancel_the_ask_and_any_visible_approval() {
    let edit = |text: &str| {
        json!({
            "sessionUpdate": "tool_call", "toolCallId": "edit", "kind": "edit", "title": "Edit sample",
            "content": [{"type": "diff", "path": "sample.txt", "oldText": "before", "newText": text}],
        })
    };
    let mut peer = in_turn();
    update(&mut peer, edit("first"));
    let conflicted = frame(&mut peer, ask(json!("ask"), edit("second")));
    assert!(matches!(conflicted.as_slice(), [Out::Reply(_)]));
    assert_eq!(outcome(&conflicted), json!({"outcome": "cancelled"}));

    for malformed_options in [false, true] {
        let mut peer = in_turn();
        update(&mut peer, edit("first"));
        let request = approval(&frame(&mut peer, ask(json!("ask"), edit("first"))));
        let conflicted = if malformed_options {
            let mut changed = ask(json!("other"), edit("second"));
            changed["params"]["options"] = json!([]);
            frame(&mut peer, changed)
        } else {
            let mut changed = edit("second");
            changed["sessionUpdate"] = json!("tool_call_update");
            update(&mut peer, changed)
        };
        let replies = sent(&conflicted);
        assert_eq!(replies.len(), if malformed_options { 2 } else { 1 });
        assert!(
            replies
                .iter()
                .all(|reply| reply["result"]["outcome"]["outcome"] == "cancelled")
        );
        assert!(
            conflicted
                .iter()
                .any(|out| matches!(out, Out::Cancelled { request_id } if request_id == &request))
        );
        assert!(peer.say(allow(request, None)).is_empty());
    }
}

#[test]
fn duplicate_in_flight_ids_close_without_answering_either_request() {
    for method in ["session/request_permission", "terminal/create"] {
        let mut peer = in_turn();
        let first = approval(&frame(&mut peer, ask(json!("repeat"), tool("first"))));
        let second = approval(&frame(&mut peer, ask(json!("other"), tool("second"))));
        assert!(matches!(peer.say(user("queued")).as_slice(), [Out::TurnQueued(_)]));
        let mut duplicate = ask(json!("repeat"), tool("third"));
        duplicate["method"] = json!(method);
        let out = frame(&mut peer, duplicate);
        assert!(sent(&out).is_empty());
        for request in [first, second] {
            assert!(
                out.iter()
                    .any(|out| matches!(out, Out::Cancelled { request_id } if request_id == &request))
            );
            assert!(peer.say(allow(request, None)).is_empty());
        }
        assert!(
            out.iter()
                .any(|out| matches!(out, Out::Result { error: Some(text), .. } if text.contains("reused")))
        );
        assert!(matches!(out.last(), Some(Out::Close)));
    }
}

#[test]
fn malformed_requests_cancel_permissions_or_return_invalid_request() {
    let mut peer = in_turn();
    for (field, value, remove) in [
        ("jsonrpc", Value::Null, true),
        ("result", json!({}), false),
        ("error", json!({"code": -1, "message": "test"}), false),
        ("params", json!(5), false),
    ] {
        let mut request = ask(json!("bad-ask"), tool("read"));
        if remove {
            request.as_object_mut().expect("request object").remove(field);
        } else {
            request[field] = value;
        }
        let out = frame(&mut peer, request);
        assert!(matches!(out.as_slice(), [Out::Reply(_)]));
        assert_eq!(outcome(&out), json!({"outcome": "cancelled"}));
    }
    let malformed = frame(&mut peer, json!({"jsonrpc": "2.0", "id": "bad", "method": 42}));
    let reply = sent(&malformed);
    assert_eq!(reply[0]["id"], "bad");
    assert_eq!(reply[0]["error"]["code"], -32600);

    // A valid request may use the same ID as a client-originated prompt.
    let request = approval(&frame(&mut peer, ask(json!(3), tool("read"))));
    assert_eq!(
        outcome(&peer.say(allow(request, None))),
        json!({"outcome": "selected", "optionId": "yes"})
    );

    for id in [Value::Null, json!(true), json!([]), json!({}), json!(0.5), json!("")] {
        let mut peer = in_turn();
        let out = frame(&mut peer, ask(id, tool("read")));
        assert!(sent(&out).is_empty());
        assert!(matches!(
            out.as_slice(),
            [Out::Result { error: Some(_), .. }, Out::Close]
        ));
    }
}

#[test]
fn malformed_pending_responses_fail_visibly_at_each_stage() {
    let bad = [
        json!({"result": {}}),
        json!({"jsonrpc": "2.0", "result": {}, "error": {"code": -1, "message": "test"}}),
        json!({"jsonrpc": "2.0"}),
        json!({"jsonrpc": "2.0", "error": {"code": "wrong", "message": "test"}}),
        json!({"jsonrpc": "2.0", "method": 42, "result": {}}),
        json!({"jsonrpc": "2.0", "method": "terminal/create", "result": {}}),
    ];
    // Initialize, new, load, prompt.
    for (resume, id) in [(false, 1), (false, 2), (true, 2), (false, 3)] {
        for payload in &bad {
            let mut peer = driver(resume);
            peer.open();
            if id > 1 {
                response(
                    &mut peer,
                    1,
                    json!({"protocolVersion": 1, "agentCapabilities": {"loadSession": resume}}),
                );
            }
            if id == 3 {
                response(&mut peer, 2, json!({"sessionId": "sample"}));
            }
            peer.say(user("first"));
            peer.say(user("queued"));
            let mut payload = payload.clone();
            payload["id"] = json!(id);
            let out = frame(&mut peer, payload);
            assert!(sent(&out).is_empty());
            assert!(matches!(out.last(), Some(Out::Close)));
            assert_eq!(
                out.iter()
                    .filter(|out| matches!(
                        out,
                        Out::Event(WbEvent::Error { .. }) | Out::Result { error: Some(_), .. }
                    ))
                    .count(),
                1
            );
            assert!(peer.asked.is_empty());
            assert!(peer.say(user("after close")).is_empty());
        }
    }
}

#[test]
fn unsupported_version_and_invalid_load_or_prompt_results_never_release_follow_ups() {
    for version in [Value::Null, json!(2), json!("1")] {
        let mut peer = driver(false);
        peer.open();
        peer.say(user("waiting"));
        let out = response(&mut peer, 1, json!({"protocolVersion": version}));
        assert!(
            matches!(out.as_slice(), [Out::Event(WbEvent::Error { text, .. }), Out::Close] if text.contains("protocol version"))
        );
    }
    for result in [Value::Null, json!(false), json!([])] {
        let mut peer = driver(true);
        peer.open();
        response(
            &mut peer,
            1,
            json!({"protocolVersion": 1, "agentCapabilities": {"loadSession": true}}),
        );
        peer.say(user("waiting"));
        let out = response(&mut peer, 2, result);
        assert!(
            matches!(out.as_slice(), [Out::Event(WbEvent::Error { text, .. }), Out::Close] if text.contains("invalid load result"))
        );
    }
    for result in [
        Value::Null,
        json!({}),
        json!(false),
        json!({"stopReason": false}),
        json!({"stopReason": "unknown"}),
    ] {
        let mut peer = in_turn();
        peer.say(user("queued"));
        let out = response(&mut peer, 3, result);
        assert!(sent(&out).is_empty());
        assert_eq!(
            out.iter()
                .filter(|out| matches!(out, Out::Result { error: Some(_), .. }))
                .count(),
            1
        );
        assert!(matches!(out.last(), Some(Out::Close)));
        assert!(response(&mut peer, 3, json!({"stopReason": "end_turn"})).is_empty());
    }
}

#[test]
fn stop_rejects_late_asks_until_the_next_prompt() {
    let mut peer = in_turn();
    let request = approval(&frame(&mut peer, ask(json!("first-ask"), tool("first"))));
    peer.say(user("queued"));
    peer.say(Say::Interrupt { request: "stop".into() });
    assert!(peer.say(allow(request, None)).is_empty());
    let late = frame(&mut peer, ask(json!("late-ask"), tool("late")));
    assert!(matches!(late.as_slice(), [Out::Reply(_)]));
    assert_eq!(outcome(&late), json!({"outcome": "cancelled"}));
    let result = response(&mut peer, 3, json!({"stopReason": "end_turn"}));
    assert!(matches!(
        result.as_slice(),
        [Out::Result { interrupted: true, .. }, Out::Reply(_)]
    ));
    assert!(!approval(&frame(&mut peer, ask(json!("next-ask"), tool("next")))).is_empty());
}

#[test]
fn repeated_persistent_choices_stay_hidden_and_task_progress_still_streams() {
    let mut peer = in_turn();
    let mut request = ask(json!("ask"), tool("first"));
    request["params"]["options"] = json!([
        choice("yes", "allow_once"),
        choice("no", "reject_once"),
        choice("repeat-a", "allow_always"),
        choice("repeat-b", "allow_always")
    ]);
    let request = approval(&frame(&mut peer, request));
    assert_eq!(
        outcome(&peer.say(allow(request, None))),
        json!({"outcome": "selected", "optionId": "yes"})
    );
    let out = update(
        &mut peer,
        json!({"sessionUpdate": "plan", "entries": [
            {"content":"Read sample", "priority": "medium", "status":"in_progress"}
        ]}),
    );
    assert!(
        out.iter()
            .any(|out| matches!(out, Out::Event(WbEvent::Tool { name, .. }) if name == "TodoWrite"))
    );
}

#[test]
fn generic_calls_cannot_request_permission_after_leaving_pending() {
    for status in [
        json!("completed"),
        json!("failed"),
        json!("in_progress"),
        json!("unknown"),
        Value::Null,
        json!(true),
    ] {
        for asks_pending in [true, false] {
            let mut peer = in_turn();
            let mut call = tool("read");
            call["sessionUpdate"] = json!("tool_call");
            call["status"] = status.clone();
            update(&mut peer, call.clone());

            // A later status update cannot erase a finished, running or malformed status.
            call["sessionUpdate"] = json!("tool_call_update");
            call["status"] = json!("pending");
            update(&mut peer, call.clone());
            if !asks_pending {
                call.as_object_mut().expect("tool call").remove("status");
            }
            let out = frame(&mut peer, ask(json!("ask"), call));
            assert!(matches!(out.as_slice(), [Out::Reply(_)]));
            assert_eq!(outcome(&out), json!({"outcome": "cancelled"}));
        }
    }

    let mut peer = in_turn();
    let mut malformed = tool("read");
    malformed["status"] = json!({"fake": "pending"});
    let out = frame(&mut peer, ask(json!("bad"), malformed));
    assert_eq!(outcome(&out), json!({"outcome": "cancelled"}));
    let out = frame(&mut peer, ask(json!("retry"), tool("read")));
    assert_eq!(outcome(&out), json!({"outcome": "cancelled"}));
}

fn approval_input(out: &[Out]) -> &Value {
    out.iter()
        .find_map(|out| match out {
            Out::Event(WbEvent::Approval { tool, input, .. }) => {
                assert_eq!(tool, "ACP tool");
                Some(input)
            }
            _ => None,
        })
        .expect("approval with input")
}

#[test]
fn approval_input_contains_argv_and_every_edit() {
    let mut peer = in_turn();
    let raw_input = json!({"command": ["make", "check", "a b"], "cwd": "/sample", "flag": false});
    let command = json!({"toolCallId": "build", "title": "Build", "kind": "execute", "rawInput": raw_input});
    let out = frame(&mut peer, ask(json!("build"), command));
    let input = approval_input(&out);
    assert_eq!(input["title"], "Build");
    assert_eq!(input["kind"], "execute");
    assert_eq!(input["rawInput"], raw_input);
    assert!(input.get("command").is_none() && input.get("cmd").is_none());

    let content = json!([
        {"type": "diff", "path": "a.rs", "oldText": "old a", "newText": "new a"},
        {"type": "diff", "path": "b.rs", "oldText": "old b", "newText": "new b"}
    ]);
    let locations = json!([{"path": "a.rs"}, {"path": "b.rs"}]);
    let edit = json!({"toolCallId": "edit", "title": "Edit samples", "kind": "edit", "content": content, "locations": locations});
    let out = frame(&mut peer, ask(json!("edit"), edit));
    let input = approval_input(&out);
    assert_eq!(input["content"], content);
    assert_eq!(input["locations"], locations);
}

#[test]
fn updates_refine_the_tool_before_an_ask_and_allow_a_fresh_decision_after_mutation() {
    let mut peer = in_turn();
    let mut call = tool("read");
    call["sessionUpdate"] = json!("tool_call");
    call["rawInput"] = json!({});
    update(&mut peer, call.clone());

    call["sessionUpdate"] = json!("tool_call_update");
    call["title"] = json!("Read a.rs");
    call["rawInput"] = json!({"path": "a.rs"});
    update(&mut peer, call.clone());
    let out = frame(&mut peer, ask(json!("first"), call.clone()));
    assert_eq!(approval_input(&out)["rawInput"], json!({"path": "a.rs"}));
    let old_ask = approval(&out);

    call["title"] = json!("Read b.rs");
    call["rawInput"] = json!({"path": "b.rs"});
    let out = update(&mut peer, call.clone());
    assert_eq!(outcome(&out), json!({"outcome": "cancelled"}));
    assert!(
        out.iter()
            .any(|out| matches!(out, Out::Cancelled { request_id } if request_id == &old_ask))
    );
    assert!(
        out.iter()
            .any(|out| matches!(out, Out::Event(WbEvent::Notice { text, .. })
        if text.contains("cancelled the pending approval")))
    );
    let out = frame(&mut peer, ask(json!("fresh"), call));
    assert_eq!(approval_input(&out)["rawInput"], json!({"path": "b.rs"}));
    let fresh_ask = approval(&out);
    assert!(peer.say(allow(old_ask, None)).is_empty());
    assert_eq!(
        outcome(&peer.say(allow(fresh_ask, None))),
        json!({"outcome": "selected", "optionId": "yes"})
    );
}

#[test]
fn methodless_requests_cannot_hide_behind_response_correlation() {
    let mut peer = in_turn();
    for id in [json!("unused"), json!("3"), json!(77)] {
        let out = sent(&frame(&mut peer, json!({"jsonrpc": "2.0", "id": id, "params": {}})));
        assert_eq!(out[0]["id"], id);
        assert_eq!(out[0]["error"]["code"], -32600);
    }
    // A response for the string ID never satisfies the numeric prompt ID.
    assert!(
        frame(
            &mut peer,
            json!({"jsonrpc": "2.0", "id": "3", "result": {"stopReason": "end_turn"}})
        )
        .is_empty()
    );
    assert!(
        response(&mut peer, 3, json!({"stopReason": "end_turn"}))
            .iter()
            .any(|out| matches!(out, Out::Result { error: None, .. }))
    );

    for id in [json!("ask"), json!(3)] {
        let mut peer = in_turn();
        let request = approval(&frame(&mut peer, ask(json!("ask"), tool("read"))));
        let out = frame(&mut peer, json!({"jsonrpc": "2.0", "id": id, "params": {}}));
        assert!(sent(&out).is_empty());
        assert!(matches!(out.last(), Some(Out::Close)));
        assert!(
            out.iter()
                .any(|out| matches!(out, Out::Cancelled { request_id } if request_id == &request))
        );
        assert!(out.iter().any(|out| matches!(out, Out::Result { error: Some(_), .. })));
        assert!(peer.say(allow(request, None)).is_empty());
    }
}

#[test]
fn ordinary_prompt_failures_leave_the_connection_and_queue_usable() {
    for (payload, stopped) in [
        (json!({"result": {"stopReason": "refusal"}}), false),
        (json!({"result": {"stopReason": "max_tokens"}}), false),
        (json!({"result": {"stopReason": "max_turn_requests"}}), false),
        (json!({"error": {"code": -32603, "message": "rate limit"}}), false),
        (json!({"error": {"code": -32603, "message": "stopped"}}), true),
    ] {
        let mut peer = in_turn();
        peer.say(user("queued"));
        if stopped {
            peer.say(Say::Interrupt { request: "stop".into() });
        }
        let mut reply = payload;
        reply["jsonrpc"] = json!("2.0");
        reply["id"] = json!(3);
        let out = frame(&mut peer, reply.clone());
        assert_eq!(
            out.iter()
                .filter(|out| matches!(out, Out::Result {error: Some(_), interrupted, ..} if *interrupted == stopped))
                .count(),
            1
        );
        let next = sent(&out);
        assert_eq!(next.len(), 1);
        assert_eq!(next[0]["params"]["prompt"][0]["text"], "queued");
        assert!(frame(&mut peer, reply).is_empty());
        assert!(
            response(&mut peer, 4, json!({"stopReason": "end_turn"}))
                .iter()
                .any(|out| matches!(out, Out::Result { error: None, .. }))
        );
        assert_eq!(methods(&peer.say(user("later"))), ["session/prompt"]);
    }
}

#[test]
fn invalid_json_while_waiting_fails_open_or_the_active_turn() {
    for (resume, progressed) in [(false, false), (false, true), (true, true)] {
        let mut peer = driver(resume);
        peer.open();
        if progressed {
            response(
                &mut peer,
                1,
                json!({"protocolVersion": 1, "agentCapabilities": {"loadSession": resume}}),
            );
        }
        let out = peer.read("{invalid JSON");
        assert!(
            matches!(out.as_slice(), [Out::Event(WbEvent::Error { text, .. }), Out::Close] if text.contains("invalid JSON"))
        );
    }
    let mut peer = in_turn();
    peer.say(user("queued"));
    let out = peer.read("{invalid JSON");
    assert!(
        matches!(out.as_slice(), [Out::Result { error: Some(text), .. }, Out::Close] if text.contains("invalid JSON"))
    );
    assert!(peer.say(user("after close")).is_empty());
}

#[test]
fn reused_tool_ids_start_with_fresh_state_before_the_next_queued_turn() {
    for completed in [false, true] {
        let mut peer = in_turn();
        let first_content = json!([{"type": "diff", "path": "first.txt", "newText": "first"}]);
        update(
            &mut peer,
            json!({
                "sessionUpdate": "tool_call", "toolCallId": "reused", "kind": "edit",
                "status": "pending", "content": first_content
            }),
        );
        let bare = json!({"toolCallId": "reused"});
        let old = frame(&mut peer, ask(json!("rpc-id"), bare.clone()));
        assert_eq!(approval_input(&old)["content"], first_content);
        let old = approval(&old);

        if completed {
            let out = update(
                &mut peer,
                json!({
                    "sessionUpdate": "tool_call_update", "toolCallId": "reused", "status": "completed"
                }),
            );
            assert!(
                out.iter()
                    .any(|out| matches!(out, Out::Event(WbEvent::ToolResult { .. })))
            );
            assert_eq!(outcome(&out), json!({"outcome": "cancelled"}));
        } else {
            approval(&frame(&mut peer, ask(json!("second-rpc"), tool("another"))));
        }
        assert!(matches!(peer.say(user("next")).as_slice(), [Out::TurnQueued(_)]));
        let ended = response(&mut peer, 3, json!({"stopReason": "end_turn"}));
        let replies = sent(&ended);
        let (prompt, expired) = replies.split_last().expect("next queued prompt");
        assert_eq!(prompt["method"], "session/prompt");
        if completed {
            assert!(expired.is_empty());
        } else {
            assert_eq!(expired.len(), 2);
            for id in ["rpc-id", "second-rpc"] {
                let matching: Vec<_> = expired.iter().filter(|reply| reply["id"] == id).collect();
                assert_eq!(matching.len(), 1);
                assert_eq!(matching[0]["result"]["outcome"]["outcome"], "cancelled");
            }
        }
        assert!(response(&mut peer, 3, json!({"stopReason": "end_turn"})).is_empty());

        let new = frame(&mut peer, ask(json!("rpc-id"), bare.clone()));
        assert_eq!(approval_input(&new), &json!({}));
        assert!(
            new.iter()
                .any(|out| matches!(out, Out::Event(WbEvent::Tool { id, .. }) if id == "reused"))
        );
        let new = approval(&new);
        assert_ne!(old, new);
        assert!(peer.say(allow(old, None)).is_empty());
        assert_eq!(
            outcome(&peer.say(Say::Deny {
                request_id: new,
                message: None
            })),
            json!({"outcome": "selected", "optionId": "no"})
        );

        let second_content = json!([{"type": "diff", "path": "second.txt", "newText": "second"}]);
        update(
            &mut peer,
            json!({
                "sessionUpdate": "tool_call_update", "toolCallId": "reused", "kind": "edit",
                "status": "pending", "content": second_content
            }),
        );
        let out = frame(&mut peer, ask(json!("new"), bare));
        assert_eq!(approval_input(&out)["content"], second_content);
        let approved = peer.say(allow(approval(&out), None));
        assert_eq!(outcome(&approved), json!({"outcome": "selected", "optionId": "yes"}));
    }
}

#[test]
fn valid_completion_ends_a_call_even_with_a_malformed_preview() {
    for (status, is_error) in [("completed", false), ("failed", true)] {
        let mut peer = in_turn();
        let call = tool("read");
        let visible = approval(&frame(&mut peer, ask(json!("first"), call.clone())));

        let out = update(
            &mut peer,
            json!({
                "sessionUpdate": "tool_call_update", "toolCallId": "read", "status": status,
                "content": false, "rawInput": {"path": "untrusted"}, "rawOutput": "untrusted"
            }),
        );
        assert!(
            out.iter()
                .any(|out| matches!(out, Out::Cancelled { request_id } if request_id == &visible))
        );
        assert!(out.iter().any(|out| matches!(out, Out::Event(WbEvent::ToolResult {
            id, output, is_error: error, ..
        }) if id == "read" && output.is_empty() && *error == is_error)));
        assert!(peer.say(allow(visible, None)).is_empty());

        let out = frame(&mut peer, ask(json!("retry"), call));
        assert_eq!(outcome(&out), json!({"outcome": "cancelled"}));
        let duplicate = update(
            &mut peer,
            json!({
                "sessionUpdate": "tool_call_update", "toolCallId": "read", "status": status
            }),
        );
        assert!(
            !duplicate
                .iter()
                .any(|out| matches!(out, Out::Event(WbEvent::ToolResult { .. })))
        );
    }
}

#[test]
fn idle_permission_requests_cannot_close_a_tool_in_the_next_turn() {
    for valid_envelope in [true, false] {
        let mut peer = in_turn();
        response(&mut peer, 3, json!({"stopReason": "end_turn"}));
        let mut late = ask(
            json!("same-rpc"),
            json!({
                "toolCallId": "reused", "status": "completed", "rawInput": "stale"
            }),
        );
        if !valid_envelope {
            late["jsonrpc"] = json!("1.0");
        }
        let out = frame(&mut peer, late);
        assert_eq!(outcome(&out), json!({"outcome": "cancelled"}));
        assert!(peer.calls.is_empty() && peer.asking.is_empty() && peer.open_calls.is_empty());

        assert_eq!(methods(&peer.say(user("second"))), ["session/prompt"]);
        let out = frame(&mut peer, ask(json!("same-rpc"), tool("reused")));
        assert!(approval_input(&out).get("rawInput").is_none());
        let decided = peer.say(allow(approval(&out), None));
        assert_eq!(outcome(&decided), json!({"outcome": "selected", "optionId": "yes"}));
    }
}
