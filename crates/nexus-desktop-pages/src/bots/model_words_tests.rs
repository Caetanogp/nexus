use nexus_client::bots::BotEffort;
use nexus_workbench::agent_models::Model;
use nexus_workbench::event::{Effort, SessionAgent};

use super::*;

fn model(id: &str, name: &str, efforts: &[Effort], default: bool) -> Model {
    Model {
        id: id.into(),
        name: name.into(),
        efforts: efforts.to_vec(),
        synthetic_default: default,
        resolved_id: None,
        fast: false,
    }
}

/// Bots name Claude Code by the registry's id; the sessions name it `claude`. An agent this build has not is none.
#[test]
fn a_bot_names_its_agent_either_way() {
    assert_eq!(bot_agent("claude-code"), Some(SessionAgent::Claude));
    assert_eq!(bot_agent("claude"), Some(SessionAgent::Claude));
    assert_eq!(bot_agent("codex"), Some(SessionAgent::Codex));
    assert_eq!(bot_agent("cursor"), None);
}

/// The panel offers only the levels a bot carries, and the bot's level reads back as the session's.
#[test]
fn levels_a_bot_cannot_carry_are_not_offered() {
    let catalog = [model(
        "gpt-6",
        "GPT-6",
        &[Effort::Minimal, Effort::Low, Effort::High, Effort::Ultra],
        false,
    )];
    let offered: Vec<Effort> = efforts(SessionAgent::Codex, &catalog, Some("gpt-6"))
        .into_iter()
        .map(|(effort, _)| effort)
        .collect();
    assert!(
        !offered.contains(&Effort::Minimal) && !offered.contains(&Effort::Ultra),
        "{offered:?}"
    );
    assert!(offered.contains(&Effort::High), "{offered:?}");
    assert_eq!(session_effort(Some(BotEffort::Xhigh)), Some(Effort::Xhigh));
    assert_eq!(session_effort(Some(BotEffort::Unknown)), None);
    assert_eq!(bot_effort(Effort::Ultra), None);
}

/// A search keeps the models whose name or id holds it; the default entry is the row with no model.
#[test]
fn rows_follow_the_search_and_the_default_has_no_model() {
    let catalog = [
        model("default", "Default (Opus 5.5)", &[], true),
        model("claude-sonnet-5-5", "Sonnet 5.5", &[], false),
    ];
    let all = rows(SessionAgent::Claude, &catalog, "");
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].0.model, None);
    let found = rows(SessionAgent::Claude, &catalog, "SONNET");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0.model.as_deref(), Some("claude-sonnet-5-5"));
    assert!(picked(&found[0].0, Some("anthropic/claude-sonnet-5-5")));
}

/// A bot with no model runs Default, so the catalog's Default row is the one in use, even when the catalog doesn't
/// mark it synthetic and the row carries the id `default`.
#[test]
fn no_model_is_the_default_row() {
    let catalog = [
        model("default", "Default (recommended)", &[], false),
        model("claude-opus-5-5", "Opus 5.5", &[], false),
    ];
    let all = rows(SessionAgent::Claude, &catalog, "");
    assert!(picked(&all[0].0, None));
    assert!(picked(&all[0].0, Some("default")));
    assert!(!picked(&all[1].0, None));
}

/// The chip names the catalog's model, else the bot's id; it says Default for no level, and Fast only when on.
#[test]
fn the_chip_says_the_model_and_its_level() {
    let levels = [(Effort::Low, "Low"), (Effort::High, "High")];
    let catalog = [model("claude-sonnet-5-5", "Sonnet 5.5", &[], false)];
    assert_eq!(
        model_name(SessionAgent::Claude, &catalog, Some("claude-sonnet-5-5")),
        "Sonnet 5.5"
    );
    assert_eq!(model_name(SessionAgent::Claude, &catalog, Some("gone-1")), "gone-1");
    assert_eq!(effort_words(&levels, None, None).as_deref(), Some("Default"));
    assert_eq!(
        effort_words(&levels, Some(Effort::High), Some(true)).as_deref(),
        Some("High · Fast")
    );
    assert_eq!(effort_words(&[], None, Some(false)), None);
}

/// The chat's mark names the next runs' model, and their level only where the model takes one.
#[test]
fn the_mark_says_what_the_next_runs_use() {
    let catalog = [
        model("claude-sonnet-5-5", "Sonnet 5.5", &[Effort::Low, Effort::High], false),
        model("claude-haiku-5-5", "Haiku 5.5", &[], false),
    ];
    let mark = |model: &str| ModelMark {
        after: "r1".into(),
        model: Some(model.into()),
        effort: Some(BotEffort::High),
        fast: false,
    };
    assert_eq!(
        mark_words(SessionAgent::Claude, &catalog, &mark("claude-sonnet-5-5")),
        "Next runs use Sonnet 5.5 · High"
    );
    assert_eq!(
        mark_words(SessionAgent::Claude, &catalog, &mark("claude-haiku-5-5")),
        "Next runs use Haiku 5.5"
    );
}
