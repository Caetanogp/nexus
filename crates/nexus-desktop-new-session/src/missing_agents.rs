//! The rows under the model panel's models for the agents that can't run where a new session starts: the fold, each
//! agent, what a search finds, and the words on them. The app's `workspace/missing_agents.rs` draws the rows and their
//! right pane.

use nexus_workbench::agent_models::Model;
use nexus_workbench::driver::label;
use nexus_workbench::event::SessionAgent;

use crate::harness::install_command;

/// One row under the models, after the model rows in the cursor's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingRow {
    /// The fold over every agent that can't run here, with how many.
    Fold(usize),
    Agent(SessionAgent),
}

impl MissingRow {
    /// The row's key for `sync_model_rows`, which keeps the cursor on it while rows come and go.
    pub fn key(self) -> String {
        match self {
            MissingRow::Fold(_) => "missing:fold".into(),
            MissingRow::Agent(agent) => format!("missing:{}", agent.as_str()),
        }
    }
}

/// The models each agent that can't run here would run once it can, so a search finds it by one. Only OpenCode has
/// them: Gateway's usable models, which it reaches through its injected `nexus` provider while the person is signed
/// in.
#[derive(Debug, Default)]
pub struct Runs {
    pub opencode: Vec<Model>,
}

impl Runs {
    fn of(&self, agent: SessionAgent) -> &[Model] {
        match agent {
            SessionAgent::Opencode => &self.opencode,
            _ => &[],
        }
    }
}

/// The rows under the panel's models as the list draws them: the place the agents would run in, whether the fold is
/// open, and the models each agent would run.
pub struct MissingView {
    /// The server the agents would run on; None: this computer.
    pub place: Option<String>,
    /// The fold is open.
    pub open: bool,
    /// The models each agent would run.
    pub runs: Runs,
}

/// The model a search finds for `agent`: the first one it would run whose name or id holds the query. The row stays
/// the agent's Install row, and [`runs_label`] names that model on its quiet line.
pub fn matched_model<'a>(agent: SessionAgent, query: &str, runs: &'a Runs) -> Option<&'a Model> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return None;
    }
    runs.of(agent)
        .iter()
        .find(|model| model.name.to_lowercase().contains(&query) || model.id.to_lowercase().contains(&query))
}

/// The quiet line of a row a search found by a model it would run: names the model.
pub fn runs_label(model: &Model) -> String {
    format!("Runs {}", if model.name.is_empty() { &model.id } else { &model.name })
}

/// The rows under the models: none when every agent runs. A search lists the agents whose name matches, or whose
/// model it would run does, with no fold. Otherwise the fold comes first, and each agent follows it while it is open.
pub fn missing_rows(missing: &[SessionAgent], open: bool, query: &str, runs: &Runs) -> Vec<MissingRow> {
    let query = query.trim().to_lowercase();
    if !query.is_empty() {
        return missing
            .iter()
            .filter(|agent| {
                label(**agent).to_lowercase().contains(&query) || matched_model(**agent, &query, runs).is_some()
            })
            .map(|agent| MissingRow::Agent(*agent))
            .collect();
    }
    if missing.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![MissingRow::Fold(missing.len())];
    if open {
        rows.extend(missing.iter().map(|agent| MissingRow::Agent(*agent)));
    }
    rows
}

/// The fold's words. Closed, it counts the agents; open, it is their heading. `place` is a server's name.
pub fn fold_label(count: usize, open: bool, place: Option<&str>) -> String {
    let place = place.map_or_else(|| "here".to_string(), |place| format!("on {place}"));
    match (open, count) {
        (true, _) => format!("Not set up {place}"),
        (false, 1) => format!("1 agent not set up {place}"),
        (false, count) => format!("{count} agents not set up {place}"),
    }
}

/// The right pane's main button: an installed agent that can't run sessions updates; a missing one installs.
pub fn install_label(installed: bool, place: Option<&str>) -> String {
    let verb = if installed { "Update" } else { "Install" };
    match place {
        Some(place) => format!("{verb} on {place}"),
        None => format!("{verb} in Terminal"),
    }
}

/// The command the side pane's Terminal runs. `server` is where the session starts (its id and ssh target) and
/// `terminal_on` the server the Terminal's shells run on: a Terminal already on that server runs the command bare,
/// and one on this computer reaches the server over ssh.
pub fn terminal_command(
    agent: SessionAgent,
    gateway: &str,
    server: Option<(&str, &str)>,
    terminal_on: Option<&str>,
) -> Option<String> {
    let on_server = server.is_some_and(|(id, _)| terminal_on == Some(id));
    // A shell on the server runs the server's command, not the one for this computer's system.
    if on_server && let Some(coding) = agent.coding() {
        return Some(coding.entry().install.command.to_string());
    }
    let ssh = server.filter(|(id, _)| terminal_on != Some(*id)).map(|(_, ssh)| ssh);
    install_command(agent, gateway, ssh)
}

#[cfg(test)]
#[path = "missing_agents_tests.rs"]
mod tests;
