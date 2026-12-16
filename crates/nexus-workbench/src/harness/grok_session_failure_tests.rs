use super::*;
use serde_json::json;

#[test]
fn recognizes_only_the_grok_bind_failure() {
    let session_id = "test-session";
    let message = "workspace session not found: test-session — call bind_local_session() first";
    let error = json!({"error": "tool_execution_failed", "message": message});
    assert!(is_bind_error(&error, session_id));
    for session_id in ["test\nsession", "test\rsession"] {
        let message = format!("workspace session not found: {session_id} — call bind_local_session() first");
        assert!(!is_bind_error(
            &json!({"error": "tool_execution_failed", "message": message}),
            session_id
        ));
    }
    assert!(!is_bind_error(&error, "different-session"));
    assert!(!is_bind_error(
        &json!({"error": "tool_execution_failed", "message": "File not found. call bind_local_session() first"}),
        session_id
    ));
    assert!(!is_bind_error(
        &json!({"type": "MCP", "output": {"OkayOutput": message}}),
        session_id
    ));
    assert!(!is_bind_error(
        &json!({"error": "other", "message": message}),
        session_id
    ));
}

#[test]
fn notice_uses_the_supplied_path_and_filesystem_reading() {
    assert_eq!(
        format_notice(
            Path::new("/custom/tmp"),
            Some(FreeSpace {
                inodes: available_inodes(100, 0),
                bytes: 6_100_000_000,
            }),
        ),
        "Grok could not set up its session, so its tools can't run. \
         Check that /custom/tmp has free space and inodes, then start the session again.\n\
         /custom/tmp: 0 inodes free, 6.1 GB free"
    );
}

#[test]
fn notice_omits_an_unavailable_filesystem_reading() {
    assert_eq!(
        format_notice(Path::new("/tmp"), None),
        "Grok could not set up its session, so its tools can't run. \
         Check that /tmp has free space and inodes, then start the session again."
    );
}

#[test]
fn notice_keeps_space_when_the_filesystem_reports_no_inode_limit() {
    let text = format_notice(
        Path::new("/tmp"),
        Some(FreeSpace {
            inodes: available_inodes(0, 0),
            bytes: 6_100_000_000,
        }),
    );
    assert_eq!(text.lines().nth(1), Some("/tmp: 6.1 GB free"));
}

#[test]
fn the_allocation_unit_uses_the_block_size_when_the_fragment_size_is_zero() {
    assert_eq!(allocation_unit(0, 4096), 4096);
    assert_eq!(allocation_unit(1024, 4096), 1024);
}
