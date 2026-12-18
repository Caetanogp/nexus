use super::*;
use core::prelude::v1::test;
use nexus_workbench::event::SessionAgent::{Claude, Codex, Opencode};

fn model(id: &str, name: &str, usable: bool, off: bool) -> ModelChoice {
    ModelChoice {
        id: id.into(),
        name: name.into(),
        maker: "openai".into(),
        hint: (!usable && !off).then(|| "Coming soon".into()),
        usable,
        off,
        output_usd: None,
    }
}

#[test]
fn models_that_cant_be_picked_list_by_name_and_follow_the_search() {
    let models = [
        model("openai/gpt-6", "GPT-6", false, true),
        model("anthropic/opus", "Opus", true, false),
        model("openai/gpt-5", "GPT-5", false, true),
        model("x/coming", "Soon", false, false),
        model(AUTO, "Auto", false, false),
    ];
    let names = |query| {
        unavailable_models(&models, query)
            .into_iter()
            .map(|row| match row {
                Unavailable::Blocked(model) => format!("blocked {}", model.name),
                Unavailable::Soon(model) => format!("soon {}", model.name),
                Unavailable::Agent { .. } => unreachable!("no agent rows from models"),
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(names(""), ["blocked GPT-5", "blocked GPT-6", "soon Soon"]);
    assert_eq!(names(" gpt-6 "), ["blocked GPT-6"]);
    assert_eq!(names("OPENAI/"), ["blocked GPT-5", "blocked GPT-6"]);
    assert!(names("opus").is_empty(), "a usable model is listed with the models");
}

#[test]
fn a_switch_refusal_names_the_agent_that_cant_switch() {
    assert_eq!(switch_refusal(Claude, Claude), None);
    assert_eq!(
        switch_refusal(Claude, Codex),
        None,
        "Claude Code and Codex hand a session over"
    );
    assert_eq!(
        switch_refusal(Claude, Opencode).as_deref(),
        Some("OpenCode can't take over a session. Start a new session for it.")
    );
    assert_eq!(
        switch_refusal(Opencode, Claude).as_deref(),
        Some("This OpenCode session keeps its agent. Start a new session for Claude Code.")
    );
    for from in SessionAgent::ALL {
        for to in SessionAgent::ALL {
            assert_eq!(switch_refusal(from, to).is_none(), from == to || can_switch(from, to));
        }
    }
}

#[test]
fn a_session_lists_the_agents_it_cant_switch_to_by_the_search() {
    let offered = [Claude, Codex, Opencode];
    let agents = |query| {
        unswitchable_agents(Claude, &offered, query)
            .into_iter()
            .map(|row| match row {
                Unavailable::Agent { agent, .. } => agent,
                _ => unreachable!("only agent rows"),
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(agents(""), [Opencode]);
    assert_eq!(agents("open"), [Opencode]);
    assert!(agents("codex").is_empty(), "Codex takes the session over");
}
