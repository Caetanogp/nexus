use super::*;

fn model(id: &str, maker: &str, usable: bool, off: bool) -> ModelChoice {
    ModelChoice {
        id: id.into(),
        name: id.to_uppercase(),
        maker: maker.into(),
        hint: None,
        usable,
        off,
        output_usd: None,
    }
}

// The std attribute by path: the crate's prelude can bring GPUI's own `test` into scope.
#[::core::prelude::v1::test]
fn each_agent_offers_auto_and_its_own_makers_usable_models() {
    let models = [
        model("anthropic/sonnet", "anthropic", true, false),
        model("openai/gpt", "openai", true, false),
        model("anthropic/old", "anthropic", false, false),
        model("anthropic/blocked", "Anthropic", true, true),
        model("google/gemini", "google", true, false),
    ];
    let ids = |agent: &str| -> Vec<Option<String>> {
        model_options(agent, &models)
            .into_iter()
            .map(|option| option.id)
            .collect()
    };
    assert_eq!(ids("claude"), [None, Some("anthropic/sonnet".into())]);
    assert_eq!(ids("codex"), [None, Some("openai/gpt".into())]);
    assert_eq!(ids("opencode"), [None], "an agent with no known maker offers Auto only");
    assert_eq!(model_options("claude", &models)[0].label, "Auto");
}

#[::core::prelude::v1::test]
fn a_model_stays_picked_only_while_the_agent_offers_it() {
    let models = [model("anthropic/sonnet", "anthropic", true, false)];
    let claude = model_options("claude", &models);
    let codex = model_options("codex", &models);
    assert_eq!(
        keep_model(Some("anthropic/sonnet".into()), &claude),
        Some("anthropic/sonnet".into())
    );
    assert_eq!(keep_model(Some("anthropic/sonnet".into()), &codex), None);
    assert_eq!(model_label(None, &claude), "Auto");
    assert_eq!(model_label(Some("anthropic/sonnet"), &claude), "ANTHROPIC/SONNET");
    assert_eq!(model_label(Some("gone/model"), &claude), "gone/model");
}

#[::core::prelude::v1::test]
fn a_name_is_taken_whatever_its_case_and_spaces() {
    let names = ["CI Doctor", "Nexus"];
    assert!(name_taken(" ci doctor ", names));
    assert!(name_taken("NEXUS", names));
    assert!(!name_taken("CI Doctor 2", names));
    assert!(!name_taken("  ", names), "an empty name is the form's other error");
}

#[::core::prelude::v1::test]
fn the_form_says_its_limits_projects_and_owner_plainly() {
    assert_eq!(limits_line(), "20 runs an hour · asks before merge or deploy");
    let projects = ["Web", "API", "Docs"].map(|name| ProjectChoice {
        id: name.to_lowercase(),
        name: name.into(),
        repos: Vec::new(),
    });
    let picked = |ids: &[&str]| -> Vec<String> { ids.iter().map(|id| id.to_string()).collect() };
    assert_eq!(works_in_label(&[], &projects), "Pick projects");
    assert_eq!(works_in_label(&picked(&["web"]), &projects), "Web");
    assert_eq!(works_in_label(&picked(&["web", "api"]), &projects), "Web and API");
    assert_eq!(
        works_in_label(&picked(&["web", "api", "docs"]), &projects),
        "Web and 2 more"
    );
    assert_eq!(
        owner_help("Acme", true, false, "CI Doctor", Some("Ana")),
        "Acts as you, on your plan. Its work says \"CI Doctor, for Ana\"."
    );
    assert_eq!(
        owner_help("Acme", true, false, "", Some("Ana")),
        "Acts as you, on your plan."
    );
    assert_eq!(
        owner_help("Acme", true, true, "CI Doctor", Some("Ana")),
        "Runs on Acme's budget as the GitHub App. Starts with an empty memory."
    );
    assert_eq!(
        owner_help("Acme", false, false, "CI Doctor", None),
        "Acts as you, on your plan. Only Acme admins can make company bots."
    );
}
