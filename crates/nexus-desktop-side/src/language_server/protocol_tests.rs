use super::*;
use gpui_kit::component::input::Rope;
use lsp_types::FormattingOptions;

fn session(supported: bool) -> Session {
    session_with_capabilities(json!({"textDocumentSync": 2, "documentFormattingProvider": supported})).0
}

fn session_with_capabilities(capabilities: Value) -> (Session, mpsc::UnboundedReceiver<DiagnosticBatch>) {
    let initialized = serde_json::from_value::<InitializeResult>(json!({"capabilities": capabilities})).unwrap();
    let (updates, diagnostics) = mpsc::unbounded_channel();
    let mut session = Session {
        folder: json!({}),
        settings: json!({}),
        capabilities: initialized.into(),
        documents: HashMap::new(),
        pending: HashMap::new(),
        diagnostic_due: HashMap::new(),
        next_request: 1,
    };
    session.command(Command::Open {
        id: 2,
        file: OpenFile {
            uri: Url::parse("file:///project/main.c").unwrap(),
            text: Rope::from("int n=1;\n"),
            language: "c",
            version: 2,
            updates,
        },
    });
    (session, diagnostics)
}

fn request_format() -> (Command, oneshot::Receiver<QueryResult>) {
    let (reply, receive) = oneshot::channel();
    let command = Command::Query {
        id: 2,
        version: 2,
        feature: Feature::Format(FormattingOptions {
            tab_size: 2,
            insert_spaces: true,
            ..FormattingOptions::default()
        }),
        offset: 0,
        reply,
    };
    (command, receive)
}

#[test]
fn formatting_uses_the_capability_and_distinguishes_empty_responses_from_errors() {
    let (command, mut reply) = request_format();
    assert!(session(false).command(command).is_none());
    assert_eq!(reply.try_recv().unwrap(), Err(QueryError::Unsupported));

    let mut session = session(true);
    let (command, mut reply) = request_format();
    let request = session.command(command).unwrap();
    assert_eq!(request["method"], "textDocument/formatting");
    assert_eq!(
        request["params"]["options"],
        json!({"tabSize": 2, "insertSpaces": true})
    );
    assert!(request["params"].get("position").is_none());

    session.message(json!({"id": request["id"], "error": {"code": -32603, "message": "rustfmt is missing"}}));
    assert_eq!(
        reply.try_recv().unwrap(),
        Err(QueryError::Rejected("rustfmt is missing".into()))
    );

    let (command, mut reply) = request_format();
    let request = session.command(command).unwrap();
    session.message(json!({"id": request["id"], "result": null}));
    assert_eq!(reply.try_recv().unwrap(), Ok(Value::Null));
}

#[test]
fn formatting_session_drops_a_reply_from_an_old_document_version() {
    let mut session = session(true);
    let (command, mut reply) = request_format();
    let request = session.command(command).unwrap();
    session.command(Command::Change {
        id: 2,
        version: 3,
        text: Rope::from("int n=2;\n"),
    });
    session.message(json!({"id": request["id"], "result": []}));
    assert_eq!(reply.try_recv().unwrap(), Err(QueryError::Stale));
}

#[test]
fn pulled_diagnostics_use_the_requested_version_and_refresh_after_changes() {
    let (mut session, mut updates) = session_with_capabilities(json!({
        "textDocumentSync": 2,
        "diagnosticProvider": {
            "identifier": "test",
            "interFileDependencies": true,
            "workspaceDiagnostics": false,
        },
    }));
    assert!(session.ready_diagnostics().is_empty());
    session.diagnostic_due.insert(2, Instant::now());
    let old = session.ready_diagnostics().pop().unwrap();

    session.command(Command::Change {
        id: 2,
        version: 3,
        text: Rope::from("🦀x\n"),
    });
    let result = json!({
        "kind": "full",
        "items": [{
            "range": {"start": {"line": 0, "character": 2}, "end": {"line": 0, "character": 3}},
            "message": "unknown name",
        }],
    });
    session.message(json!({"id": old["id"], "result": result}));
    assert!(updates.try_recv().is_err());

    let refresh = session.message(json!({"method": "workspace/diagnostic/refresh", "id": "refresh"}));
    assert_eq!(
        refresh.unwrap(),
        json!({"jsonrpc": "2.0", "id": "refresh", "result": null})
    );
    session.diagnostic_due.insert(2, Instant::now());
    let request = session.ready_diagnostics().pop().unwrap();
    assert_eq!(request["method"], "textDocument/diagnostic");
    assert_eq!(request["params"]["identifier"], "test");
    assert_eq!(request["params"]["textDocument"]["uri"], "file:///project/main.c");

    session.message(json!({"id": request["id"], "result": result}));
    let report = updates.try_recv().unwrap();
    assert_eq!(report.version, 3);
    assert_eq!(report.diagnostics[0].range.start.character, 1);
    assert_eq!(report.diagnostics[0].range.end.character, 2);

    session.message(json!({"method": "workspace/diagnostic/refresh", "id": "again"}));
    session.command(Command::Close(2));
    assert!(session.diagnostic_due.is_empty());
}
