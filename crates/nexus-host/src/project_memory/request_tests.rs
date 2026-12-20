use super::*;

const PROJECT: &str = "prj_1";

fn op() -> String {
    Uuid::now_v7().to_string()
}

#[test]
fn the_title_is_the_name_then_the_description_then_the_first_line_with_text() {
    let long = "x".repeat(300);
    let cases = [
        (
            json!({"text": "body", "name": " Release ", "description": "d"}),
            "Release".to_string(),
        ),
        (json!({"text": "body", "description": "Why"}), "Why".to_string()),
        (
            json!({"text": "\n  \n  First words\nSecond"}),
            "First words".to_string(),
        ),
        (json!({"text": long}), "x".repeat(200)),
    ];
    for (arguments, expected) in cases {
        assert_eq!(title(&arguments).as_deref(), Ok(expected.as_str()), "{arguments}");
    }
    assert!(title(&json!({"text": "  \n "})).is_err());
}

#[test]
fn a_retry_with_the_same_operation_sends_the_same_request() {
    let key = op();
    let arguments = json!({"text": "Use the VPN", "operationId": key});
    let first = derive("remember", &arguments, PROJECT, 3, None, "test-instance").expect("a create");
    let again = derive("remember", &arguments, PROJECT, 3, None, "test-instance").expect("a create");
    assert_eq!(first, again);
    assert_eq!(
        (first.method.as_str(), first.path.as_str()),
        ("POST", "/v1/projects/prj_1/memory/notes")
    );
    assert_eq!(first.key, key);
    assert_eq!(first.generation, 3);
    assert_eq!(first.body.as_ref().expect("a body")["id"], first.note);
    // Another change of the same text is another note.
    let other = derive(
        "remember",
        &json!({"text": "Use the VPN", "operationId": op()}),
        PROJECT,
        3,
        None,
        "test-instance",
    );
    assert_ne!(other.expect("a create").note, first.note);
}

#[test]
fn remember_saves_to_the_project_and_refuses_another_scope() {
    for scope in ["shared", "repository", "personal"] {
        let arguments = json!({"text": "x", "scope": scope, "operationId": op()});
        assert!(
            derive("remember", &arguments, PROJECT, 1, None, "test-instance").is_err(),
            "{scope}"
        );
    }
    let project = json!({"text": "x", "scope": "project", "operationId": op()});
    assert!(derive("remember", &project, PROJECT, 1, None, "test-instance").is_ok());
    assert!(
        derive("remember", &json!({"text": "x"}), PROJECT, 1, None, "test-instance").is_err(),
        "no operation id"
    );
}

#[test]
fn an_edit_names_the_revision_read_and_keeps_the_title_and_tags_seen() {
    let seen = Seen {
        title: "Release".into(),
        tags: vec!["ops".into()],
    };
    let edit = |arguments: Value| derive("edit", &arguments, PROJECT, 1, Some(&seen), "test-instance");
    let sent = edit(json!({"id": "note_1234", "version": v(1, 4, "note_1234"), "text": "New", "operationId": op()}))
        .expect("an edit");
    assert_eq!((sent.method.as_str(), sent.if_match), ("PUT", Some(4)));
    assert_eq!(sent.path, "/v1/projects/prj_1/memory/notes/note_1234");
    assert_eq!(
        sent.body,
        Some(json!({"title": "Release", "body": "New", "tags": ["ops"]}))
    );
    let renamed = edit(
        json!({"id": "note_1234", "version": v(1, 4, "note_1234"), "text": "New", "name": "Ship", "operationId": op()}),
    );
    assert_eq!(renamed.expect("an edit").body.expect("a body")["title"], "Ship");

    // No version, or one from before a reset: nothing goes. A version older than the cache's is sent as it is, so
    // Gateway refuses it rather than the cache's revision overwriting a change the agent never read.
    assert_eq!(
        edit(json!({"id": "note_1234", "text": "New", "operationId": op()})).expect_err("refused"),
        NO_VERSION
    );
    assert!(
        edit(json!({"id": "note_1234", "version": v(0, 4, "note_1234"), "text": "New", "operationId": op()})).is_err()
    );
    let stale = edit(json!({"id": "note_1234", "version": v(1, 3, "note_1234"), "text": "New", "operationId": op()}));
    assert_eq!(stale.expect("sent").if_match, Some(3));
    assert!(
        derive(
            "edit",
            &json!({"id": "note_1234", "version": v(1, 4, "note_1234"), "text": "x", "operationId": op()}),
            PROJECT,
            1,
            None,
            "test-instance"
        )
        .is_err()
    );
}

/// The version recall gives for `note` at `generation` and `revision`, in the test cache.
fn v(generation: u64, revision: i64, note: &str) -> String {
    version(generation, revision, "test-instance", note)
}

#[test]
fn a_version_names_its_note_and_its_store_and_is_checked_before_anything_is_sent() {
    let seen = Seen {
        title: "Release".into(),
        tags: vec![],
    };
    let token = v(1, 4, "note_aaaa");
    // Desktop's shape: generation, revision, a 16-hex tag, and an empty draft part.
    let parts: Vec<&str> = token.splitn(4, '.').collect();
    assert_eq!((parts[0], parts[1], parts[2].len(), parts[3]), ("1", "4", 16, ""));
    for tool in ["edit", "forget"] {
        let call = |version: &str, binding: &str| {
            let arguments = json!({"id": "note_bbbb", "version": version, "text": "x", "operationId": op()});
            derive(tool, &arguments, PROJECT, 1, Some(&seen), binding)
        };
        // Another note's token, at the same revision: refused before anything is sent.
        assert_eq!(
            call(&token, "test-instance").expect_err("refused"),
            BAD_VERSION,
            "{tool}"
        );
        // The note's own token from another store, or one that does not parse.
        assert_eq!(
            call(&v(1, 4, "note_bbbb"), "other-instance").expect_err("refused"),
            BAD_VERSION,
            "{tool}"
        );
        assert_eq!(
            call("1.x.abc.", "test-instance").expect_err("refused"),
            BAD_VERSION,
            "{tool}"
        );
        // The note's own token from before a purge: the memory generation moved.
        assert!(call(&v(0, 4, "note_bbbb"), "test-instance").is_err(), "{tool}");
        assert_eq!(
            call(&v(1, 4, "note_bbbb"), "test-instance").expect("sent").if_match,
            Some(4),
            "{tool}"
        );
    }
}

#[test]
fn forget_names_the_revision_read_and_any_gateway_note_id() {
    let sent = derive(
        "forget",
        &json!({"id": "Ab_-0123", "version": v(1, 2, "Ab_-0123"), "operationId": op()}),
        PROJECT,
        1,
        None,
        "test-instance",
    )
    .expect("a delete");
    assert_eq!(
        (sent.method.as_str(), sent.if_match, sent.body),
        ("DELETE", Some(2), None)
    );
    for id in ["short", "has space1", &"x".repeat(129)] {
        let arguments = json!({"id": id, "version": v(1, 2, id), "operationId": op()});
        assert!(
            derive("forget", &arguments, PROJECT, 1, None, "test-instance").is_err(),
            "{id}"
        );
    }
    assert!(
        derive(
            "forget",
            &json!({"id": "Ab_-0123", "operationId": op()}),
            PROJECT,
            1,
            None,
            "test-instance"
        )
        .is_err()
    );
}

#[test]
fn only_a_recent_operation_of_a_session_can_be_tried_again() {
    let now = 2_000_000_000;
    let made = |secs: u64| Uuid::new_v7(uuid::Timestamp::from_unix(uuid::NoContext, secs, 0)).to_string();
    assert!(fresh(&made(now - 60), now).is_ok());
    assert!(fresh(&made(now - RETRY_DAYS * 86_400), now).is_ok());
    assert!(fresh(&made(now - RETRY_DAYS * 86_400 - 1), now).is_err());
    assert!(
        fresh(&Uuid::new_v4().to_string(), now).is_err(),
        "not one a session made"
    );
    assert!(fresh("op-1", now).is_err());
}
