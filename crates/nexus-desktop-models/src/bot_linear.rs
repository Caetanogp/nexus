//! A Linear trigger's filter, as Gateway matches it: every field of the filter must be in the event, with the same
//! value. A Linear event carries `kind` (`issue` or `comment`) and `action` (`create`, `update`); an issue event also
//! carries `teamId`, Linear's id for the issue's team. A comment event carries no team, so a comment trigger names
//! none.

use nexus_client::connector_reads::LinearTeam;
use serde_json::{Value, json};

/// What wakes a Linear trigger, in the form's order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LinearEvent {
    #[default]
    IssueCreated,
    IssueChanged,
    Comment,
}

impl LinearEvent {
    pub const ALL: [LinearEvent; 3] = [
        LinearEvent::IssueCreated,
        LinearEvent::IssueChanged,
        LinearEvent::Comment,
    ];

    /// The form's chip.
    pub fn label(self) -> &'static str {
        match self {
            LinearEvent::IssueCreated => "An issue is created",
            LinearEvent::IssueChanged => "An issue changes",
            LinearEvent::Comment => "A comment",
        }
    }

    /// Whether its event carries a team, so the form asks for one.
    pub fn has_team(self) -> bool {
        self != LinearEvent::Comment
    }

    fn kind_action(self) -> (&'static str, &'static str) {
        match self {
            LinearEvent::IssueCreated => ("issue", "create"),
            LinearEvent::IssueChanged => ("issue", "update"),
            LinearEvent::Comment => ("comment", "create"),
        }
    }
}

/// The filter of a trigger on `event` in team `team` (Linear's id; empty for every team). A comment names no team.
pub fn filter(event: LinearEvent, team: &str) -> Value {
    let (kind, action) = event.kind_action();
    let mut filter = json!({ "kind": kind, "action": action });
    let team = team.trim();
    if event.has_team() && !team.is_empty() {
        filter["teamId"] = json!(team);
    }
    filter
}

/// A Linear trigger's filter, read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watch {
    pub event: LinearEvent,
    /// Linear's id for the team; empty for every team.
    pub team: String,
}

/// Read a filter [`filter`] writes. None for any other shape.
pub fn read(filter: &Value) -> Option<Watch> {
    let fields = filter.as_object()?;
    if fields
        .keys()
        .any(|key| !matches!(key.as_str(), "kind" | "action" | "teamId"))
    {
        return None;
    }
    let text = |key: &str| fields.get(key).and_then(Value::as_str);
    let saved = (text("kind")?, text("action")?);
    let event = LinearEvent::ALL
        .into_iter()
        .find(|event| event.kind_action() == saved)?;
    let team = match fields.get("teamId") {
        None => String::new(),
        Some(_) if !event.has_team() => return None,
        Some(team) => team.as_str()?.to_string(),
    };
    Some(Watch { event, team })
}

/// How a row names team `team`: its name when `teams` has it, else the saved id.
pub fn team_label(team: &str, teams: &[LinearTeam]) -> String {
    teams
        .iter()
        .find(|known| known.id == team)
        .map_or(team, |known| known.name.as_str())
        .to_string()
}

/// A Linear trigger's first line; `team` as [`team_label`] gives it, empty for every team.
pub fn title(event: LinearEvent, team: &str) -> String {
    let team = if team.is_empty() { "any team" } else { team };
    match event {
        LinearEvent::IssueCreated => format!("A new issue in {team}"),
        LinearEvent::IssueChanged => format!("An issue changes in {team}"),
        LinearEvent::Comment => "A Linear comment".into(),
    }
}

#[cfg(test)]
#[path = "bot_linear_tests.rs"]
mod tests;
