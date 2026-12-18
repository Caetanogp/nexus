//! The model panel's rows that can't be picked, each with its reason. They sit under the models that can, past the
//! keyboard's rows: the arrows never land on one. The app's `workspace/blocked_models.rs` draws them.
//!
//! - Blocked: Gateway's catalog lists a model the organization's policy turns off with `allowed: false`. It shows the
//!   organization's lock. A model the organization hides is not in the catalog, so it is not listed.
//! - Coming soon: Gateway's catalog lists a model it does not run yet.
//! - An agent the open session can't switch to: the session keeps its agent, or the other agent can't take one over.

use nexus_desktop_services::model::{AUTO, ModelChoice};
use nexus_workbench::agent_switch::can_switch;
use nexus_workbench::driver::label;
use nexus_workbench::event::SessionAgent;

/// A row the panel lists but can't pick.
#[derive(Debug, Clone, PartialEq)]
pub enum Unavailable {
    /// The organization's policy turns the model off.
    Blocked(ModelChoice),
    /// Gateway lists the model, but does not run it yet.
    Soon(ModelChoice),
    /// The open session can't switch to this agent, for this reason.
    Agent { agent: SessionAgent, reason: String },
}

/// Gateway's models that can't be picked and match the panel's search, by name: the blocked ones and the ones coming
/// soon.
pub fn unavailable_models(models: &[ModelChoice], query: &str) -> Vec<Unavailable> {
    let query = query.trim().to_lowercase();
    let mut rows: Vec<_> = models
        .iter()
        .filter(|model| !model.usable && model.id != AUTO)
        .filter(|model| model.name.to_lowercase().contains(&query) || model.id.to_lowercase().contains(&query))
        .collect();
    rows.sort_by_key(|model| model.name.to_lowercase());
    rows.into_iter()
        .map(|model| {
            if model.off {
                Unavailable::Blocked(model.clone())
            } else {
                Unavailable::Soon(model.clone())
            }
        })
        .collect()
}

/// Why a session of `from` can't switch to `to`, or None when it can (`agent_switch::can_switch`).
pub fn switch_refusal(from: SessionAgent, to: SessionAgent) -> Option<String> {
    // An agent that switches can switch to itself.
    let switches = |agent| can_switch(agent, agent);
    if from == to || can_switch(from, to) {
        None
    } else if !switches(from) {
        Some(format!(
            "This {} session keeps its agent. Start a new session for {}.",
            label(from),
            label(to)
        ))
    } else {
        Some(format!(
            "{} can't take over a session. Start a new session for it.",
            label(to)
        ))
    }
}

/// The agents an open session of `current` can't switch to, among `offered`, that match the panel's search, each with
/// its reason.
pub fn unswitchable_agents(current: SessionAgent, offered: &[SessionAgent], query: &str) -> Vec<Unavailable> {
    let query = query.trim().to_lowercase();
    offered
        .iter()
        .filter(|agent| label(**agent).to_lowercase().contains(&query))
        .filter_map(|&agent| switch_refusal(current, agent).map(|reason| Unavailable::Agent { agent, reason }))
        .collect()
}

#[cfg(test)]
#[path = "unavailable_tests.rs"]
mod tests;
