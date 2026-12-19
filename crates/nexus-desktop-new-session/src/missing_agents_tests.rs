//! The rows under the models: the fold, a search, their keys and words.

use super::{MissingRow, Runs, fold_label, install_label, matched_model, missing_rows, runs_label, terminal_command};
use nexus_workbench::agent_models::Model;
use nexus_workbench::event::SessionAgent;

const BOTH: [SessionAgent; 2] = [SessionAgent::Antigravity, SessionAgent::Codex];

fn model(id: &str, name: &str) -> Model {
    Model {
        id: id.into(),
        name: name.into(),
        efforts: Vec::new(),
        synthetic_default: false,
        resolved_id: None,
        fast: false,
    }
}

/// Gateway's catalog as OpenCode would run it: one open-weight model among others.
fn gateway() -> Runs {
    Runs {
        opencode: vec![
            model("zai/glm-5.3", "GLM 5.3"),
            model("deepseek/deepseek-v4.1-flash-1017", "DeepSeek V4.1 Flash"),
        ],
    }
}

#[test]
fn the_agents_fold_into_one_row_that_opens_to_one_row_each() {
    assert_eq!(
        missing_rows(&[], true, "", &Runs::default()),
        Vec::new(),
        "no row when every agent runs"
    );
    assert_eq!(
        missing_rows(&BOTH, false, "", &Runs::default()),
        vec![MissingRow::Fold(2)]
    );
    assert_eq!(
        missing_rows(&BOTH, true, "  ", &Runs::default()),
        vec![
            MissingRow::Fold(2),
            MissingRow::Agent(SessionAgent::Antigravity),
            MissingRow::Agent(SessionAgent::Codex),
        ]
    );
}

#[test]
fn a_search_finds_a_folded_agent_by_its_name() {
    assert_eq!(
        missing_rows(&BOTH, false, "CODEX", &Runs::default()),
        vec![MissingRow::Agent(SessionAgent::Codex)],
        "a match lists the agent with no fold, even while the fold is closed"
    );
    assert_eq!(missing_rows(&BOTH, true, "opus", &Runs::default()), Vec::new());
}

#[test]
fn a_search_finds_a_missing_agent_by_a_model_it_would_run() {
    let missing = [SessionAgent::Opencode, SessionAgent::Codex];
    assert_eq!(
        missing_rows(&missing, false, "deepseek", &gateway()),
        vec![MissingRow::Agent(SessionAgent::Opencode)],
        "the model's id matches, and the row is still the agent's install row"
    );
    assert_eq!(
        missing_rows(&missing, false, "v4.1 flash", &gateway()),
        vec![MissingRow::Agent(SessionAgent::Opencode)],
        "the model's name matches too"
    );
    assert_eq!(
        missing_rows(&missing, false, "glm", &Runs::default()),
        Vec::new(),
        "no catalog, no model to match"
    );
    assert_eq!(
        missing_rows(&missing, false, "codex", &gateway()),
        vec![MissingRow::Agent(SessionAgent::Codex)],
        "a name still matches, and a model of another agent's does not"
    );
}

#[test]
fn a_model_match_names_the_model_on_the_row_and_a_name_match_does_not() {
    let runs = gateway();
    let found = matched_model(SessionAgent::Opencode, "  DEEPSEEK ", &runs).expect("the id holds the query");
    assert_eq!(runs_label(found), "Runs DeepSeek V4.1 Flash");
    assert_eq!(matched_model(SessionAgent::Opencode, "opencode", &runs), None);
    assert_eq!(
        matched_model(SessionAgent::Opencode, "", &runs),
        None,
        "an empty search matches no model"
    );
    assert_eq!(
        matched_model(SessionAgent::Codex, "deepseek", &runs),
        None,
        "only an agent with models can be found by one"
    );
    assert_eq!(
        runs_label(&model("deepseek/x", "")),
        "Runs deepseek/x",
        "a model with no name reads by its id"
    );
}

#[test]
fn row_keys_are_stable_while_the_count_changes() {
    assert_eq!(MissingRow::Fold(2).key(), MissingRow::Fold(3).key());
    assert_ne!(
        MissingRow::Agent(SessionAgent::Codex).key(),
        MissingRow::Agent(SessionAgent::Antigravity).key()
    );
}

#[test]
fn the_fold_names_the_place_and_fits_both_readiness_states() {
    assert_eq!(fold_label(2, false, None), "2 agents not set up here");
    assert_eq!(fold_label(1, false, None), "1 agent not set up here");
    assert_eq!(fold_label(2, true, None), "Not set up here");
    assert_eq!(
        fold_label(1, false, Some("Build server")),
        "1 agent not set up on Build server"
    );
    // An installed agent that can't run sessions sits under the fold too, so it never says "not installed".
    for open in [true, false] {
        assert!(!fold_label(2, open, None).to_lowercase().contains("installed"));
    }
}

#[test]
fn the_button_updates_an_installed_agent_and_names_a_server() {
    assert_eq!(install_label(false, None), "Install in Terminal");
    assert_eq!(install_label(true, None), "Update in Terminal");
    assert_eq!(install_label(false, Some("Build server")), "Install on Build server");
}

#[test]
fn a_terminal_on_this_computer_reaches_the_server_over_ssh_and_one_on_it_runs_bare() {
    let server = Some(("box", "dev@example"));
    assert_eq!(
        terminal_command(SessionAgent::Codex, "https://gateway", server, None).expect("Codex installer"),
        "ssh -t 'dev@example' 'npm install -g @openai/codex'"
    );
    assert_eq!(
        terminal_command(SessionAgent::Codex, "https://gateway", server, Some("box")).expect("Codex installer"),
        "npm install -g @openai/codex"
    );
    assert_eq!(
        terminal_command(SessionAgent::Codex, "https://gateway", server, Some("another")).expect("Codex installer"),
        "ssh -t 'dev@example' 'npm install -g @openai/codex'",
        "a Terminal on another server still reaches this one over ssh"
    );
    // On this computer, the command for this computer's system, which needs no Node.js for Codex.
    assert_eq!(
        terminal_command(SessionAgent::Codex, "https://gateway", None, None).expect("Codex installer"),
        SessionAgent::Codex
            .coding()
            .expect("Codex is a coding agent")
            .local_install_command()
    );
}
