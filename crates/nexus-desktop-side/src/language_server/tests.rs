use std::time::Duration;

use lsp_types::{CompletionContext, CompletionTriggerKind, Position, Range};
use serde_json::{Value, json};
use tokio::io::BufReader;

use super::*;

#[tokio::test]
async fn frames_preserve_utf8_and_reject_an_ambiguous_length() {
    let message = json!({"jsonrpc": "2.0", "id": 9, "result": "λ🦀"});
    let mut wire = Vec::new();
    protocol::write_frame(&mut wire, &message).await.unwrap();
    protocol::write_frame(&mut wire, &json!({"jsonrpc": "2.0", "result": null}))
        .await
        .unwrap();
    let mut reader = BufReader::new(wire.as_slice());
    assert_eq!(protocol::read_frame(&mut reader).await.unwrap(), Some(message));
    assert!(protocol::read_frame(&mut reader).await.unwrap().is_some());
    assert!(protocol::read_frame(&mut reader).await.unwrap().is_none());

    let mut reader = BufReader::new(b"Content-Length: 2\r\nContent-Length: 3\r\n\r\n{}".as_slice());
    assert!(protocol::read_frame(&mut reader).await.is_err());
}

#[test]
fn unicode_positions_and_incremental_edits_respect_crlf() {
    let source = Rope::from_str("🦀a\r\nβ株");
    assert_eq!(text::server_position(&source, "🦀".len()), Position::new(0, 2));
    assert_eq!(
        text::editor_position(&source, Position::new(0, 2)),
        Some(Position::new(0, 1))
    );
    assert_eq!(
        text::editor_position(&source, Position::new(0, 50)),
        Some(Position::new(0, 2))
    );
    assert_eq!(text::editor_position(&source, Position::new(9, 1)), None);

    let without_cr = Rope::from_str("🦀a\nβ株");
    let change = text::incremental_change(&source, &without_cr);
    assert_eq!(change.range, Some(Range::new(Position::new(0, 3), Position::new(1, 0))));
    assert_eq!(change.text, "\n");

    let changed = Rope::from_str("🦀b\r\nβ株");
    let change = text::incremental_change(&source, &changed);
    assert_eq!(change.range, Some(Range::new(Position::new(0, 2), Position::new(0, 3))));
    assert_eq!(change.text, "b");
}

async fn query(document: &Document, feature: Feature, offset: usize) -> Value {
    tokio::time::timeout(
        Duration::from_secs(20),
        document
            .query(document.version(), feature, offset)
            .expect("live server"),
    )
    .await
    .expect("server responded in time")
    .expect("server returned a result")
    .expect("server accepted the request")
}

#[tokio::test]
#[ignore = "requires an installed clangd"]
async fn clangd_answers_for_unsaved_buffers_and_shares_the_project_process() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let main = root.join("main.c");
    let helper = root.join("helper.h");
    let header = "static inline int double_value(int value) { return value * 2; }\n";
    let source = "#include \"helper.h\"\nint main(void) { return /* 🦀 */ double_value(3); }\n";
    std::fs::write(&main, source).unwrap();
    std::fs::write(&helper, header).unwrap();
    std::fs::write(root.join("compile_flags.txt"), "-Wall\n").unwrap();

    let servers = Servers::new(Arc::new(|| true));
    let connection = servers.connection(&root, &main, Arc::new(|| true)).unwrap();
    let sibling = servers.connection(&root, &helper, Arc::new(|| true)).unwrap();
    assert!(Arc::ptr_eq(&connection.server, &sibling.server));
    let (document, mut diagnostics) = connection.open(Rope::from_str(source));
    let (other, _other_diagnostics) = sibling.open(Rope::from_str(header));

    let offset = source.find("double_value").unwrap() + 2;
    let hover = query(&document, Feature::Hover, offset).await;
    assert!(hover.to_string().contains("double_value"), "{hover}");
    let definition = query(&document, Feature::Definition, offset).await;
    assert!(definition.to_string().contains("helper.h"), "{definition}");

    let unformatted = source.replace(") { return", "){return");
    let buffer = Rope::from(unformatted.as_str());
    document.change(buffer.clone());
    let edits = query(
        &document,
        Feature::Format(FormattingOptions {
            tab_size: 2,
            insert_spaces: true,
            ..FormattingOptions::default()
        }),
        0,
    )
    .await;
    let formatted = formatting::Patch::read(&buffer, edits).unwrap().unwrap();
    assert!(formatted.text().contains("int main(void) {"));
    assert_eq!(std::fs::read_to_string(&main).unwrap(), source);

    let partial = source.replace("double_value(3)", "double_val");
    document.change(Rope::from_str(&partial));
    let offset = partial.find("double_val").unwrap() + "double_val".len();
    let completions = query(
        &document,
        Feature::Completion(CompletionContext {
            trigger_kind: CompletionTriggerKind::INVOKED,
            trigger_character: None,
        }),
        offset,
    )
    .await;
    assert!(completions.to_string().contains("double_value"), "{completions}");

    let invalid = source.replace("double_value(3)", "an_unknown_name");
    document.change(Rope::from_str(&invalid));
    let version = document.version();
    let report = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let report = diagnostics.recv().await.expect("diagnostics channel stayed open");
            if report.version == version
                && report
                    .diagnostics
                    .iter()
                    .any(|item| item.message.contains("an_unknown_name"))
            {
                break report;
            }
        }
    })
    .await
    .expect("unsaved source produced diagnostics");
    assert!(!report.diagnostics.is_empty());

    document.close();
    let hover = query(&other, Feature::Hover, header.find("double_value").unwrap() + 2).await;
    assert!(hover.to_string().contains("double_value"), "{hover}");
}
