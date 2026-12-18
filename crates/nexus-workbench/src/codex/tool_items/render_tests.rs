use serde_json::json;

use super::{ToolKind, file_change};

#[test]
fn a_diff_line_starting_with_a_multi_byte_character_does_not_panic() {
    let change =
        json!({"path": "a.txt", "kind": {"type": "update"}, "diff": "@@ -1 +1 @@\n-old\n+new\né context\n ü kept"});
    let (tool, input) = file_change(&change);
    assert_eq!(tool, "Edit");
    assert_eq!(input["old_string"], "old\né context\nü kept");
    assert_eq!(input["new_string"], "new\né context\nü kept");
}

/// File changes as `codex-cli` 0.163.0 reported them: a new file, then an edit.
#[test]
fn shows_file_changes_as_writes_and_edits() {
    let added = json!({"type":"fileChange","id":"exec-a","changes":[{"path":"/r/notes.txt","kind":{"type":"add"},"diff":"one\ntwo\n"}],"status":"completed"});
    assert_eq!(
        ToolKind::FileChange.calls(&added),
        [(
            "exec-a".into(),
            "Write".into(),
            json!({"file_path": "/r/notes.txt", "content": "one\ntwo\n"})
        )]
    );
    let edited = json!({"type":"fileChange","id":"exec-b","changes":[
        {"path":"/r/notes.txt","kind":{"type":"update","move_path":null},"diff":"@@ -1,2 +1,2 @@\n one\n-two\n+three\n"},
        {"path":"/r/old.txt","kind":{"type":"delete"},"diff":"gone\n"}],"status":"declined"});
    assert_eq!(
        ToolKind::FileChange.calls(&edited),
        [
            (
                "exec-b".into(),
                "Edit".into(),
                json!({"file_path": "/r/notes.txt", "old_string": "one\ntwo", "new_string": "one\nthree"})
            ),
            (
                "exec-b:1".into(),
                "Edit".into(),
                json!({"file_path": "/r/old.txt", "old_string": "gone\n", "new_string": ""})
            ),
        ]
    );
    assert_eq!(ToolKind::FileChange.outcome(&edited), ("Declined.".into(), true));
}

#[test]
fn uses_the_single_parsed_command_or_falls_back_to_the_full_command() {
    let mut item = json!({
        "id": "exec",
        "command": "/bin/sh -c 'echo hello'",
        "commandActions": [{"type": "unknown", "command": "echo hello"}]
    });
    assert_eq!(
        ToolKind::Command.calls(&item),
        [("exec".into(), "Bash".into(), json!({"command": "echo hello"}))]
    );
    item["commandActions"] = json!([{"command": "echo"}, {"command": "hello"}]);
    assert_eq!(
        ToolKind::Command.calls(&item),
        [(
            "exec".into(),
            "Bash".into(),
            json!({"command": "/bin/sh -c 'echo hello'"})
        )]
    );
}

#[test]
fn marks_nonzero_command_exit_as_error_and_keeps_output() {
    let item = json!({"status": "completed", "aggregatedOutput": "boom", "exitCode": 2});
    assert_eq!(ToolKind::Command.outcome(&item), ("boom".into(), true));
}

#[test]
fn prefers_the_mcp_error_message_over_result_text() {
    let item = json!({
        "status": "failed",
        "error": {"message": "MCP request failed"},
        "result": {"content": [{"type": "text", "text": "Partial result"}]}
    });
    assert_eq!(ToolKind::Mcp.outcome(&item), ("MCP request failed".into(), true));
}

#[test]
fn keeps_dynamic_tool_text_when_the_tool_reports_failure() {
    let item = json!({
        "success": false,
        "contentItems": [
            {"type": "inputText", "text": "First line"},
            {"type": "inputImage", "imageUrl": "data:image/png;base64,aGk="},
            {"type": "inputText", "text": "Last line"}
        ]
    });
    assert_eq!(ToolKind::Dynamic.outcome(&item), ("First line\nLast line".into(), true));
}
