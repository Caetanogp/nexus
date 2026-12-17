//! What the New bot form offers and says, as plain functions: the Model options for a coding agent, a name already
//! in use, the limits line, and the labels of its selects.

use nexus_desktop_services::model::ModelChoice;

use super::ProjectChoice;

/// The runs an hour a new bot gets: Gateway's `BotLimits.runsPerHour` default. The bot's Overview changes it.
pub const RUNS_PER_HOUR: u32 = 20;

/// One row of the Model select: `None` is Auto, the agent's own default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelOption {
    pub id: Option<String>,
    pub label: String,
}

/// The catalog maker whose models a coding agent runs: Claude Code runs Anthropic's, Codex runs OpenAI's.
fn maker_of(agent: &str) -> Option<&'static str> {
    match agent {
        "claude" => Some("anthropic"),
        "codex" => Some("openai"),
        _ => None,
    }
}

/// Auto first, then the catalog's usable models the agent runs, in the catalog's order.
pub fn model_options(agent: &str, models: &[ModelChoice]) -> Vec<ModelOption> {
    let auto = ModelOption {
        id: None,
        label: "Auto".into(),
    };
    let Some(maker) = maker_of(agent) else {
        return vec![auto];
    };
    std::iter::once(auto)
        .chain(
            models
                .iter()
                .filter(|model| model.usable && !model.off && model.maker.eq_ignore_ascii_case(maker))
                .map(|model| ModelOption {
                    id: Some(model.id.clone()),
                    label: model.name.clone(),
                }),
        )
        .collect()
}

/// The picked model, kept only while the agent still offers it.
pub fn keep_model(picked: Option<String>, options: &[ModelOption]) -> Option<String> {
    picked.filter(|id| options.iter().any(|option| option.id.as_deref() == Some(id)))
}

/// The label a picked model shows: Auto, its name, or its id when the catalog no longer lists it.
pub fn model_label(picked: Option<&str>, options: &[ModelOption]) -> String {
    match picked {
        None => "Auto".into(),
        Some(id) => options
            .iter()
            .find(|option| option.id.as_deref() == Some(id))
            .map(|option| option.label.clone())
            .unwrap_or_else(|| id.to_string()),
    }
}

/// Whether `name` is the name of a bot the person sees already, whatever its case and spaces.
pub fn name_taken<'a>(name: &str, names: impl IntoIterator<Item = &'a str>) -> bool {
    let name = name.trim();
    !name.is_empty() && names.into_iter().any(|other| other.trim().eq_ignore_ascii_case(name))
}

/// The line over the footer: what a new bot may do before its Overview changes it.
pub fn limits_line() -> String {
    format!("{RUNS_PER_HOUR} runs an hour · asks before merge or deploy")
}

/// The Works in select's label: the projects picked, by name.
pub fn works_in_label(picked: &[String], projects: &[ProjectChoice]) -> String {
    let names: Vec<&str> = projects
        .iter()
        .filter(|project| picked.contains(&project.id))
        .map(|project| project.name.as_str())
        .collect();
    match names.as_slice() {
        [] => "Pick projects".into(),
        [one] => (*one).into(),
        [one, two] => format!("{one} and {two}"),
        [one, rest @ ..] => format!("{one} and {} more", rest.len()),
    }
}

/// The help under Owner: who the bot acts as and pays with, and how its work is signed.
pub fn owner_help(org: &str, admin: bool, company: bool, name: &str, first_name: Option<&str>) -> String {
    let name = name.trim();
    let signed = match (name.is_empty(), first_name) {
        (false, Some(first)) if !company => format!(" Its work says \"{name}, for {first}\"."),
        _ => String::new(),
    };
    match (admin, company) {
        (true, true) => format!("Runs on {org}'s budget as the GitHub App. Starts with an empty memory."),
        (false, _) => format!("Acts as you, on your plan.{signed} Only {org} admins can make company bots."),
        (true, false) => format!("Acts as you, on your plan.{signed}"),
    }
}

#[cfg(test)]
#[path = "choices_tests.rs"]
mod tests;
