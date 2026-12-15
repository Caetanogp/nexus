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
