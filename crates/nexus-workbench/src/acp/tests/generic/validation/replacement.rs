use super::*;

#[test]
fn malformed_replacement_permissions_expire_the_visible_ask() {
    for status in [None, Some(json!("completed")), Some(Value::Null)] {
        let mut peer = in_turn();
        let shown = approval(&frame(&mut peer, ask(json!("original"), tool("read"))));
        let mut call = tool("read");
        if let Some(status) = &status {
            call["status"] = status.clone();
        }
        let mut invalid = ask(json!("malformed"), call);
        invalid["jsonrpc"] = json!("1.0");
        let out = frame(&mut peer, invalid);
        let replies = sent(&out);
        assert_eq!(replies.len(), 2);
        assert_eq!(replies[0]["id"], "original");
        assert_eq!(replies[1]["id"], "malformed");
        assert!(
            replies
                .iter()
                .all(|reply| reply["result"]["outcome"]["outcome"] == "cancelled")
        );
        assert!(
            out.iter()
                .any(|out| matches!(out, Out::Cancelled {request_id} if request_id == &shown))
        );
        assert!(peer.say(allow(shown, None)).is_empty());

        let out = frame(&mut peer, ask(json!("fresh"), tool("read")));
        if status.is_some() {
            assert_eq!(outcome(&out), json!({"outcome": "cancelled"}));
        } else {
            let fresh = approval(&out);
            assert_eq!(
                outcome(&peer.say(allow(fresh, None))),
                json!({"outcome": "selected", "optionId": "yes"})
            );
        }
    }
}

fn edit(text: &str) -> Value {
    json!({
        "toolCallId": "edit", "kind": "edit", "title": "Edit sample",
        "content": [{"type": "diff", "path": "sample.txt", "oldText": "before", "newText": text}],
        "rawInput": {"replacement": text}
    })
}

#[test]
fn disputed_input_requires_an_update_or_all_disputed_fields_in_one_fresh_ask() {
    for recover_with_update in [false, true] {
        let mut peer = in_turn();
        let first = approval(&frame(&mut peer, ask(json!("first"), edit("old"))));
        let out = frame(&mut peer, ask(json!("replacement"), edit("new")));
        assert_eq!(sent(&out).len(), 2);
        assert!(
            sent(&out)
                .iter()
                .all(|reply| reply["result"]["outcome"]["outcome"] == "cancelled")
        );
        assert!(
            out.iter()
                .any(|out| matches!(out, Out::Cancelled {request_id} if request_id == &first))
        );
        assert!(peer.say(allow(first.clone(), None)).is_empty());

        let details = edit("new");
        let bare = json!({"toolCallId": "edit", "kind": "edit", "title": "Edit sample"});
        let mut only_content = bare.clone();
        only_content["content"] = details["content"].clone();
        let mut only_input = bare.clone();
        only_input["rawInput"] = details["rawInput"].clone();

        for (id, partial) in [
            ("bare", bare.clone()),
            ("diff", only_content.clone()),
            ("input", only_input.clone()),
        ] {
            assert_eq!(
                outcome(&frame(&mut peer, ask(json!(id), partial))),
                json!({"outcome": "cancelled"})
            );
        }

        let mut incomplete = details.clone();
        incomplete.as_object_mut().expect("edit object").remove("title");
        assert_eq!(
            outcome(&frame(&mut peer, ask(json!("no-title"), incomplete))),
            json!({"outcome": "cancelled"})
        );

        let fresh = if recover_with_update {
            only_content["sessionUpdate"] = json!("tool_call_update");
            update(&mut peer, only_content);
            assert_eq!(
                outcome(&frame(&mut peer, ask(json!("still-partial"), bare.clone()))),
                json!({"outcome": "cancelled"})
            );
            only_input["sessionUpdate"] = json!("tool_call_update");
            update(&mut peer, only_input);
            bare
        } else {
            details.clone()
        };
        let out = frame(&mut peer, ask(json!("fresh"), fresh));
        assert_eq!(approval_input(&out)["content"], details["content"]);
        assert_eq!(approval_input(&out)["rawInput"], details["rawInput"]);
        let fresh = approval(&out);
        assert!(peer.say(allow(first, None)).is_empty());
        assert_eq!(
            outcome(&peer.say(allow(fresh, None))),
            json!({"outcome": "selected", "optionId": "yes"})
        );
    }
}

#[test]
fn correlated_rpc_protocol_errors_close_before_the_next_prompt() {
    for code in [-32700, -32600, -32601, -32602] {
        for stopped in [false, true] {
            let mut peer = in_turn();
            peer.say(user("queued"));
            if stopped {
                peer.say(Say::Interrupt { request: "stop".into() });
            }
            let reply = json!({"jsonrpc": "2.0", "id": 3, "error": {"code": code, "message": "Invalid request"}});
            let out = frame(&mut peer, reply.clone());
            assert!(sent(&out).is_empty());
            assert!(
                matches!(out.as_slice(), [Out::Result { error: Some(text), interrupted, .. }, Out::Close]
                if text.contains("Invalid request") && *interrupted == stopped)
            );
            assert!(frame(&mut peer, reply).is_empty());
        }
    }

    // A stray error cannot terminate the prompt with a different numeric ID.
    let mut peer = in_turn();
    let stray = json!({"jsonrpc": "2.0", "id": 7, "error": {"code": -32600, "message": "Stray"}});
    assert!(frame(&mut peer, stray).is_empty());
    assert!(
        response(&mut peer, 3, json!({"stopReason": "end_turn"}))
            .iter()
            .any(|out| matches!(out, Out::Result { error: None, .. }))
    );
}

#[test]
fn null_preview_fields_do_not_erase_input_or_resolve_a_dispute() {
    let mut peer = in_turn();
    let raw_input = json!({"command": ["build", "a b"], "cwd": "/sample"});
    let content = json!([
        {"type": "diff", "path": "a.rs", "oldText": "before a", "newText": "after a"},
        {"type": "diff", "path": "b.rs", "oldText": "before b", "newText": "after b"}
    ]);
    let locations = json!([{"path": "a.rs"}, {"path": "b.rs"}]);
    update(
        &mut peer,
        json!({
            "sessionUpdate": "tool_call", "toolCallId": "build", "status": "pending",
            "title": "Build", "kind": "execute", "rawInput": raw_input, "content": content, "locations": locations
        }),
    );
    let nulls = json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "build",
        "rawInput": null, "content": null, "locations": null, "title": null
    });
    update(&mut peer, nulls.clone());
    let bare = json!({"toolCallId": "build"});
    let out = frame(&mut peer, ask(json!("first"), bare.clone()));
    let input = approval_input(&out);
    assert_eq!(input["rawInput"], raw_input);
    assert_eq!(input["content"], content);
    assert_eq!(input["locations"], locations);
    assert_eq!(input["title"], "Build");
    let first = approval(&out);

    assert!(update(&mut peer, nulls.clone()).is_empty());
    let replacement = json!({"toolCallId": "build", "rawInput": {"command": ["check"]}});
    let out = frame(&mut peer, ask(json!("replacement"), replacement.clone()));
    assert!(
        out.iter()
            .any(|out| matches!(out, Out::Cancelled {request_id} if request_id == &first))
    );
    assert!(peer.say(allow(first, None)).is_empty());

    update(&mut peer, nulls.clone());
    assert_eq!(
        outcome(&frame(&mut peer, ask(json!("bare"), bare))),
        json!({"outcome": "cancelled"})
    );
    assert_eq!(
        outcome(&frame(&mut peer, ask(json!("null"), nulls))),
        json!({"outcome": "cancelled"})
    );
    let mut full = replacement;
    full["kind"] = json!("execute");
    full["title"] = json!("Build");
    full["content"] = content.clone();
    full["locations"] = locations;
    let out = frame(&mut peer, ask(json!("fresh"), full));
    assert_eq!(approval_input(&out)["rawInput"], json!({"command": ["check"]}));
    assert_eq!(approval_input(&out)["content"], content);
}

#[test]
fn conflicting_replacement_cannot_hide_a_newly_disclosed_diff() {
    let mut peer = in_turn();
    let before = json!({
        "sessionUpdate": "tool_call", "toolCallId": "edit", "kind": "edit",
        "rawInput": {"replacement": "a"}
    });
    update(&mut peer, before);
    let mut after = edit("b");
    assert_eq!(
        outcome(&frame(&mut peer, ask(json!("conflicting"), after.clone()))),
        json!({"outcome": "cancelled"})
    );

    let mut incomplete = after.clone();
    incomplete.as_object_mut().expect("edit object").remove("content");
    let retry = frame(&mut peer, ask(json!("without-diff"), incomplete));
    assert!(matches!(retry.as_slice(), [Out::Reply(_)]));
    assert_eq!(outcome(&retry), json!({"outcome": "cancelled"}));

    after["sessionUpdate"] = json!("tool_call_update");
    update(&mut peer, after.clone());
    let out = frame(&mut peer, ask(json!("updated"), json!({"toolCallId": "edit"})));
    assert_eq!(approval_input(&out)["content"], after["content"]);
    assert_eq!(approval_input(&out)["rawInput"], after["rawInput"]);
}

#[test]
fn all_new_preview_fields_survive_omitted_null_and_repeated_partial_retries() {
    for (key, value) in [
        ("kind", json!("edit")),
        ("title", json!("Apply changes")),
        ("name", json!("sample_tool")),
        ("rawInput", json!({"value": "new"})),
        (
            "content",
            json!([{"type": "diff", "path": "sample.txt", "newText": "new"}]),
        ),
        ("locations", json!([{"path": "sample.txt"}])),
    ] {
        for recover_with_update in [false, true] {
            let mut peer = in_turn();
            let anchor = if key == "title" { "name" } else { "title" };
            let extra = if key == "locations" { "content" } else { "locations" };
            let extra_value = if extra == "content" {
                json!([{"type": "diff", "path": "other.txt", "newText": "new"}])
            } else {
                json!([{"path": "other.txt"}])
            };
            let mut known = json!({"sessionUpdate": "tool_call", "toolCallId": "sample"});
            known[anchor] = json!("before");
            update(&mut peer, known);

            let mut complete = json!({"toolCallId": "sample"});
            complete[anchor] = json!("after");
            complete[key] = value.clone();
            let first = frame(&mut peer, ask(json!("first"), complete.clone()));
            assert_eq!(outcome(&first), json!({"outcome": "cancelled"}), "{key}");

            let mut omitted = json!({"toolCallId": "sample"});
            omitted[anchor] = json!("after");
            let mut null = omitted.clone();
            null[key] = Value::Null;
            null[extra] = extra_value.clone();

            for (id, partial) in [
                ("omitted", omitted.clone()),
                ("null-and-new", null),
                ("repeated", omitted),
            ] {
                let out = frame(&mut peer, ask(json!(id), partial));
                assert!(matches!(out.as_slice(), [Out::Reply(_)]), "{key}, {id}");
                assert_eq!(outcome(&out), json!({"outcome": "cancelled"}), "{key}, {id}");
            }
            let out = frame(&mut peer, ask(json!("now-missing-extra"), complete.clone()));
            assert_eq!(outcome(&out), json!({"outcome": "cancelled"}), "{key}");

            complete[extra] = extra_value.clone();
            let retry = if recover_with_update {
                complete["sessionUpdate"] = json!("tool_call_update");
                update(&mut peer, complete.clone());
                json!({"toolCallId": "sample"})
            } else {
                complete
            };
            let out = frame(&mut peer, ask(json!("complete"), retry));
            let input = approval_input(&out);
            assert_eq!(input[key], value, "{key}");
            assert_eq!(input[extra], extra_value, "{key}");
            assert_eq!(input[anchor], "after", "{key}");
        }
    }
}

#[test]
fn malformed_first_ask_cannot_drop_input_on_retry() {
    for malformed_version in [true, false] {
        let mut peer = in_turn();
        let call = edit("new");
        let mut malformed = ask(json!("malformed"), call.clone());
        if malformed_version {
            malformed["jsonrpc"] = json!("1.0");
        } else {
            malformed["params"]["options"] = json!([]);
        }
        assert_eq!(outcome(&frame(&mut peer, malformed)), json!({"outcome": "cancelled"}));

        let out = frame(&mut peer, ask(json!("bare"), json!({"toolCallId": "edit"})));
        assert_eq!(outcome(&out), json!({"outcome": "cancelled"}));
        let out = frame(&mut peer, ask(json!("complete"), call.clone()));
        assert_eq!(approval_input(&out)["content"], call["content"]);
        assert_eq!(approval_input(&out)["rawInput"], call["rawInput"]);
    }
}

#[test]
fn refused_complete_replacement_cannot_leave_the_previous_diff_authorized() {
    for invalid_envelope in [false, true] {
        let mut peer = in_turn();
        let mut initial = edit("a");
        initial["sessionUpdate"] = json!("tool_call");
        update(&mut peer, initial);

        let input_only = json!({"toolCallId": "edit", "rawInput": {"replacement": "b"}});
        assert_eq!(
            outcome(&frame(&mut peer, ask(json!("conflict"), input_only.clone()))),
            json!({"outcome": "cancelled"})
        );
        let mut invalid = ask(json!("invalid"), edit("b"));
        if invalid_envelope {
            invalid["jsonrpc"] = json!("1.0");
        } else {
            invalid["params"]["options"] = json!([]);
        }
        assert_eq!(outcome(&frame(&mut peer, invalid)), json!({"outcome": "cancelled"}));

        let mut partial_update = input_only;
        partial_update["sessionUpdate"] = json!("tool_call_update");
        update(&mut peer, partial_update);
        let out = frame(&mut peer, ask(json!("bare"), json!({"toolCallId": "edit"})));
        assert!(matches!(out.as_slice(), [Out::Reply(_)]));
        assert_eq!(outcome(&out), json!({"outcome": "cancelled"}));

        let mut complete = edit("b");
        complete["sessionUpdate"] = json!("tool_call_update");
        update(&mut peer, complete.clone());
        let out = frame(&mut peer, ask(json!("recovered"), json!({"toolCallId": "edit"})));
        assert_eq!(approval_input(&out)["content"], complete["content"]);
    }
}

#[test]
fn malformed_preview_shapes_never_resolve_a_dispute() {
    for (key, malformed, valid) in [
        ("content", json!(false), edit("b")["content"].clone()),
        ("content", json!([false]), edit("b")["content"].clone()),
        (
            "content",
            json!([{"type": "diff", "path": "sample.txt", "newText": false}]),
            edit("b")["content"].clone(),
        ),
        (
            "content",
            json!([{"type": "diff", "path": "sample.txt", "newText": "new", "oldText": []}]),
            edit("b")["content"].clone(),
        ),
        (
            "content",
            json!([{"type": "content", "content": {"type": "text", "text": false}}]),
            json!([{"type": "content", "content": {"type": "text", "text": "new"}}]),
        ),
        (
            "content",
            json!([{"type": "content", "content": {"type": "resource", "resource": {"uri": "file:///sample", "blob": false}}}]),
            json!([{"type": "content", "content": {"type": "resource", "resource": {"uri": "file:///sample", "blob": "AA=="}}}]),
        ),
        (
            "content",
            json!([{"type": "terminal", "terminalId": false}]),
            json!([{"type": "terminal", "terminalId": "sample"}]),
        ),
        ("locations", json!(false), json!([{"path": "sample.txt", "line": 1}])),
        (
            "locations",
            json!([{"path": "sample.txt", "line": -1}]),
            json!([{"path": "sample.txt", "line": null}]),
        ),
        ("locations", json!([{"path": false}]), json!([{"path": "sample.txt"}])),
    ] {
        for malformed_update in [false, true] {
            let mut peer = in_turn();
            update(
                &mut peer,
                json!({
                    "sessionUpdate": "tool_call", "toolCallId": "edit",
                    "rawInput": "a"
                }),
            );
            let mut fresh = json!({"toolCallId": "edit", "rawInput": false});
            fresh[key] = valid.clone();
            assert_eq!(
                outcome(&frame(&mut peer, ask(json!("conflict"), fresh.clone()))),
                json!({"outcome": "cancelled"})
            );

            let mut bad = fresh.clone();
            bad[key] = malformed.clone();
            if malformed_update {
                bad["sessionUpdate"] = json!("tool_call_update");
                update(&mut peer, bad);
            } else {
                let out = frame(&mut peer, ask(json!("malformed"), bad));
                assert!(matches!(out.as_slice(), [Out::Reply(_)]), "{key}");
                assert_eq!(outcome(&out), json!({"outcome": "cancelled"}));
            }
            let out = frame(&mut peer, ask(json!("bare"), json!({"toolCallId": "edit"})));
            assert!(
                matches!(out.as_slice(), [Out::Reply(_)]),
                "{key}, update={malformed_update}"
            );
            assert_eq!(outcome(&out), json!({"outcome": "cancelled"}));

            let out = frame(&mut peer, ask(json!("complete"), fresh));
            assert_eq!(approval_input(&out)[key], valid);
            assert_eq!(approval_input(&out)["rawInput"], false);
        }
    }
}

#[test]
fn location_lines_accept_the_u32_range_including_zero() {
    for line in [0, u64::from(u32::MAX), u64::from(u32::MAX) + 1] {
        let mut peer = in_turn();
        let locations = json!([{"path": "sample.txt", "line": line}]);
        let out = frame(
            &mut peer,
            ask(json!("line"), json!({"toolCallId": "read", "locations": locations})),
        );
        if u32::try_from(line).is_ok() {
            assert_eq!(approval_input(&out)["locations"], locations);
        } else {
            assert_eq!(outcome(&out), json!({"outcome": "cancelled"}));
        }
    }
    let mut peer = in_turn();
    let request = ask(
        json!("negative"),
        json!({
            "toolCallId": "read", "locations": [{"path": "sample.txt", "line": -1}]
        }),
    );
    assert_eq!(outcome(&frame(&mut peer, request)), json!({"outcome": "cancelled"}));
}
