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

fn turn(model: Option<&str>, agent: Option<nexus_workbench::event::SessionAgent>) -> super::Block {
    super::Block::Turn {
        seq: 0,
        at: 0,
        status: nexus_workbench::event::TurnStatus::Completed,
        duration_ms: 0,
        cost_usd: None,
        tokens: 0,
        model: model.map(String::from),
        agent,
        reverted: false,
    }
}

#[test]
fn the_last_turn_model_is_the_latest_one_this_agent_named() {
    use nexus_workbench::event::SessionAgent::{Claude, Codex};
    let blocks = vec![
        turn(Some("claude-sonnet-5-5"), None),
        turn(Some("claude-opus-5-5"), Some(Claude)),
        turn(Some("gpt-6.1-sol"), Some(Codex)),
        turn(None, Some(Claude)),
    ];
    assert_eq!(super::last_turn_model(&blocks, Claude), Some("claude-opus-5-5"));
    assert_eq!(super::last_turn_model(&blocks, Codex), Some("gpt-6.1-sol"));
    assert_eq!(super::last_turn_model(&[], Claude), None);
}

#[test]
fn a_session_on_the_default_names_a_model_before_the_agent_lists_its_models() {
    use nexus_workbench::event::SessionAgent::Claude;
    let label = super::chip_model_label;
    // After a restart: no catalog yet, the default picked, and a turn that ran on Sonnet.
    assert_eq!(label(&[], None, false, Some("claude-sonnet-5-5"), Claude), "Sonnet 5.5");
    // The catalog arrives: the chip keeps the model the session ran on.
    let catalog = vec![nexus_workbench::agent_models::Model {
        id: "default".into(),
        name: "Default".into(),
        efforts: Vec::new(),
        synthetic_default: false,
        resolved_id: Some("claude-opus-5-5".into()),
        fast: false,
    }];
    assert_eq!(
        label(&catalog, None, false, Some("claude-sonnet-5-5"), Claude),
        "Sonnet 5.5"
    );
    // A pick back to the default, waiting for the next turn, names the default.
    assert_eq!(
        label(&catalog, None, true, Some("claude-sonnet-5-5"), Claude),
        "Opus 5.5"
    );
    // A pick names its model; no turn and no catalog leave only the agent.
    assert_eq!(
        label(&[], Some("claude-haiku-5-5"), false, Some("claude-sonnet-5-5"), Claude),
        "Haiku 5.5"
    );
    assert_eq!(label(&catalog, None, false, None, Claude), "Opus 5.5");
    assert_eq!(
        label(&[], None, false, None, Claude),
        nexus_workbench::driver::label(Claude)
    );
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
