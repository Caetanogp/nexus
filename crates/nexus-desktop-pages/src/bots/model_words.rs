//! What the bot's model chip and its model panel say, from the bot and its agent's catalog (`model_panel.rs` draws
//! them). The catalog is the session panel's, read from the window.

use nexus_client::bots::{Bot, BotEffort, BotPays};
use nexus_desktop_models::bots::model_pick::ModelMark;
use nexus_desktop_new_session::form::LaunchRow;
use nexus_workbench::agent_models::Model;
use nexus_workbench::event::{Effort, SessionAgent, Via};

use crate::bot_new::AGENTS;

/// The agent a bot runs: the registry's `claude-code` or the sessions' `claude`, as the client that made it wrote it.
pub(crate) fn bot_agent(id: &str) -> Option<SessionAgent> {
    SessionAgent::parse(id.strip_suffix("-code").unwrap_or(id))
}

/// The agent's key as Gateway names it, for `agent`. None for an agent a bot cannot run.
pub(crate) fn agent_key(agent: SessionAgent) -> Option<&'static str> {
    AGENTS
        .iter()
        .map(|(key, _)| *key)
        .find(|key| bot_agent(key) == Some(agent))
}

/// The agent's name beside each of its models in the panel.
pub(crate) fn agent_label(agent: SessionAgent) -> Option<&'static str> {
    AGENTS
        .iter()
        .find(|(key, _)| bot_agent(key) == Some(agent))
        .map(|(_, label)| *label)
}

/// Every agent a bot can run, in the form's order.
pub(crate) fn bot_agents() -> impl Iterator<Item = SessionAgent> {
    AGENTS.iter().filter_map(|(key, _)| bot_agent(key))
}

/// Who pays for the bot's runs, as the session's fast rules read it (`effort::has_fast`).
pub(crate) fn bot_via(bot: &Bot) -> Via {
    match bot.pays {
        Some(BotPays::Plan) => Via::Subscription,
        _ => Via::Nexus,
    }
}

/// The bot's level as the session names it. None: Default, or a level this build does not know.
pub(crate) fn session_effort(effort: Option<BotEffort>) -> Option<Effort> {
    effort.and_then(|effort| effort.as_str()).and_then(Effort::parse)
}

/// A session level as a bot carries it. None: a bot has no such level.
pub(crate) fn bot_effort(effort: Effort) -> Option<BotEffort> {
    match effort {
        Effort::Low => Some(BotEffort::Low),
        Effort::Medium => Some(BotEffort::Medium),
        Effort::High => Some(BotEffort::High),
        Effort::Xhigh => Some(BotEffort::Xhigh),
        Effort::Max => Some(BotEffort::Max),
        _ => None,
    }
}

/// The Reasoning levels the panel offers for `model`: the model's own, less those a bot cannot carry.
pub(crate) fn efforts(agent: SessionAgent, catalog: &[Model], model: Option<&str>) -> Vec<(Effort, &'static str)> {
    nexus_desktop_models::effort::options(agent, catalog, model)
        .into_iter()
        .filter(|(effort, _)| bot_effort(*effort).is_some())
        .collect()
}

/// The panel's rows: the agent's models whose name or id holds `query`, as `(row, name)`. The agent's own default
/// model is the row with no model.
pub(crate) fn rows(agent: SessionAgent, catalog: &[Model], query: &str) -> Vec<(LaunchRow, String)> {
    let query = query.trim().to_lowercase();
    catalog
        .iter()
        .filter(|model| {
            query.is_empty() || model.name.to_lowercase().contains(&query) || model.id.to_lowercase().contains(&query)
        })
        .map(|model| {
            let row = LaunchRow {
                agent,
                model: (!model.synthetic_default).then(|| model.id.clone()),
            };
            (row, model.name.clone())
        })
        .collect()
}

/// The chip's model: the catalog's name for the bot's model, else the model Default runs, else the id as the bot has
/// it, else the agent.
pub(crate) fn model_name(agent: SessionAgent, catalog: &[Model], model: Option<&str>) -> String {
    let named = |id: &str| {
        catalog
            .iter()
            .find(|each| each.id == id || nexus_desktop_models::effort::raw_id(&each.id) == id)
            .map(|each| each.name.clone())
    };
    match model {
        Some(id) => named(id).unwrap_or_else(|| id.to_string()),
        None => nexus_desktop_sessions::code::default_model_name(catalog)
            .unwrap_or_else(|| nexus_workbench::driver::label(agent).to_string()),
    }
}

/// The chip's effort words: the level's name, or Default, with " · Fast" when the bot runs fast on a model that has
/// it. None where the model takes no level and has no fast mode.
pub(crate) fn effort_words(
    levels: &[(Effort, &'static str)],
    effort: Option<Effort>,
    fast: Option<bool>,
) -> Option<String> {
    let fast = fast.unwrap_or(false);
    if levels.is_empty() && fast {
        return Some("Fast".into());
    }
    if levels.is_empty() {
        return None;
    }
    let name = effort
        .and_then(|effort| levels.iter().find(|(level, _)| *level == effort))
        .map_or("Default", |(_, name)| *name);
    Some(if fast {
        format!("{name} · Fast")
    } else {
        name.to_string()
    })
}

/// The chat's line where the next runs change model (design board C3): "Next runs use Sonnet 5.5 · High".
pub(crate) fn mark_words(agent: SessionAgent, catalog: &[Model], mark: &ModelMark) -> String {
    let model = mark.model.as_deref();
    let name = model_name(agent, catalog, model);
    let levels = efforts(agent, catalog, model);
    match effort_words(&levels, session_effort(mark.effort), Some(mark.fast)) {
        Some(words) => format!("Next runs use {name} · {words}"),
        None => format!("Next runs use {name}"),
    }
}

/// Whether `row` is the bot's model. A bot with no model runs the catalog's Default, whose row has the id `default`.
pub(crate) fn picked(row: &LaunchRow, model: Option<&str>) -> bool {
    let raw = |id: Option<&str>| {
        id.map(nexus_desktop_models::effort::raw_id)
            .filter(|id| *id != "default")
            .map(str::to_string)
    };
    raw(row.model.as_deref()) == raw(model)
}

#[cfg(test)]
#[path = "model_words_tests.rs"]
mod tests;
