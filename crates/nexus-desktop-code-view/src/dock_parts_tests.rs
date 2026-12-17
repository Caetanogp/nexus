//! The model chip's label.

use core::prelude::v1::test;

#[test]
fn session_model_label_matches_resolved_id_for_routed_auto_models() {
    let catalog = vec![
        nexus_workbench::agent_models::Model {
            id: "default".into(),
            name: "Default".into(),
            efforts: Vec::new(),
            synthetic_default: false,
            resolved_id: Some("claude-opus-5-5".into()),
            fast: false,
        },
        nexus_workbench::agent_models::Model {
            id: "opus".into(),
            name: "Opus 5.5".into(),
            efforts: Vec::new(),
            synthetic_default: false,
            resolved_id: Some("claude-opus-5-5".into()),
            fast: false,
        },
        nexus_workbench::agent_models::Model {
            id: "gpt-6.1-sol".into(),
            name: "GPT-6.1 Sol".into(),
            efforts: Vec::new(),
            synthetic_default: false,
            resolved_id: None,
            fast: false,
        },
    ];
    assert_eq!(super::session_model_label(&catalog, "claude-opus-5-5"), "Opus 5.5");
    assert_eq!(
        super::session_model_label(&catalog, "anthropic/claude-opus-5-5"),
        "Opus 5.5"
    );
    assert_eq!(super::session_model_label(&catalog, "gpt-6.1-sol"), "GPT-6.1 Sol");
    assert_eq!(super::session_model_label(&[], "claude-opus-5-5"), "Opus 5.5");
}

#[test]
fn the_model_chip_notes_a_mode_only_off_the_default() {
    use super::mode_note;
    use nexus_workbench::event::{PermissionMode, SessionAgent};
    let default = nexus_workbench::harness::harness(SessionAgent::Claude).default_mode();
    assert_eq!(
        mode_note(SessionAgent::Claude, default),
        None,
        "the default says nothing"
    );
    let bypass = mode_note(SessionAgent::Claude, PermissionMode::BypassPermissions).expect("bypass shows");
    assert!(bypass.risky, "the riskiest mode is red");
    let edits = mode_note(SessionAgent::Claude, PermissionMode::AcceptEdits).expect("another mode shows");
    assert!(!edits.risky);
    assert!(!edits.name.is_empty());
}
