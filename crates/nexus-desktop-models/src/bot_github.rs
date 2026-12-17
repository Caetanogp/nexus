//! A GitHub trigger's filter, as Gateway matches it. A trigger fires when every field of its filter is in the event,
//! with the same value; a list is only equal to the same list. GitHub events carry `kind` (`ci_failed`, `push`,
//! `comment`, `review`), one `repo` (`owner/name`), and `branch` (a failed check) or `ref` (a push). So a trigger on
//! several repositories is one Gateway trigger per repository, and the app shows them as one row ([`groups`]).
//!
//! Triggers saved before this shape (`event`, `action`, `repositories`) never fired. [`upgrade`] says how to rewrite
//! one, or why it can't run at all.

use nexus_client::bot_triggers::{BotTrigger, BotTriggerRequest, TriggerKind};
use serde_json::{Value, json};

/// The GitHub events a trigger can wait for: the ones Gateway records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GithubEvent {
    #[default]
    CheckFails,
    Push,
    Comment,
    Review,
}

impl GithubEvent {
    pub const ALL: [GithubEvent; 4] = [
        GithubEvent::CheckFails,
        GithubEvent::Push,
        GithubEvent::Comment,
        GithubEvent::Review,
    ];

    pub fn label(self) -> &'static str {
        match self {
            GithubEvent::CheckFails => "A check fails",
            GithubEvent::Push => "A push",
            GithubEvent::Comment => "A comment",
            GithubEvent::Review => "A review",
        }
    }

    /// The event's `kind`, as Gateway records it.
    fn kind(self) -> &'static str {
        match self {
            GithubEvent::CheckFails => "ci_failed",
            GithubEvent::Push => "push",
            GithubEvent::Comment => "comment",
            GithubEvent::Review => "review",
        }
    }

    fn of_kind(kind: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|event| event.kind() == kind)
    }

    /// Whether the event names a branch: a failed check and a push do, a comment and a review don't.
    pub fn has_branch(self) -> bool {
        matches!(self, GithubEvent::CheckFails | GithubEvent::Push)
    }
}

/// The filter of one trigger on `repo`, or on any repository when None. A branch only counts for an event that has
/// one.
pub fn filter(event: GithubEvent, branch: &str, repo: Option<&str>) -> Value {
    let mut filter = json!({ "kind": event.kind() });
    let branch = branch.trim();
    if !branch.is_empty() {
        match event {
            GithubEvent::CheckFails => filter["branch"] = json!(branch),
            GithubEvent::Push => filter["ref"] = json!(format!("refs/heads/{branch}")),
            GithubEvent::Comment | GithubEvent::Review => {}
        }
    }
    if let Some(repo) = repo.map(str::trim).filter(|repo| !repo.is_empty()) {
        filter["repo"] = json!(repo);
    }
    filter
}

/// A GitHub trigger's filter, read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watch {
    pub event: GithubEvent,
    /// Empty: any branch.
    pub branch: String,
    /// None: any repository.
    pub repo: Option<String>,
}

/// Read a filter in the shape [`filter`] writes. None for any other shape.
pub fn read(filter: &Value) -> Option<Watch> {
    let fields = filter.as_object()?;
    let event = GithubEvent::of_kind(fields.get("kind")?.as_str()?)?;
    if fields
        .keys()
        .any(|key| !matches!(key.as_str(), "kind" | "branch" | "ref" | "repo"))
    {
        return None;
    }
    let text = |key: &str| fields.get(key).and_then(Value::as_str).map(str::to_string);
    let branch = text("branch")
        .or_else(|| text("ref").map(|at| at.trim_start_matches("refs/heads/").to_string()))
        .unwrap_or_default();
    Some(Watch {
        event,
        branch,
        repo: text("repo"),
    })
}

/// The repositories a row names: up to two by name, then a count. Empty for none.
pub fn repos_line(repos: &[String]) -> String {
    match repos {
        [] => String::new(),
        [one] => one.clone(),
        [one, two] => format!("{one}, {two}"),
        many => format!("{} repositories", many.len()),
    }
}

/// The triggers that show as one row, by index in `triggers`, in the order each row's first one comes: GitHub
/// triggers that are the same but for their repository make one row. Every other trigger is a row of its own.
pub fn groups(triggers: &[BotTrigger]) -> Vec<Vec<usize>> {
    let mut rows: Vec<(Option<String>, Vec<usize>)> = Vec::new();
    for (at, trigger) in triggers.iter().enumerate() {
        let key = group_key(trigger);
        match key
            .as_ref()
            .and_then(|key| rows.iter_mut().find(|(other, _)| other.as_ref() == Some(key)))
        {
            Some((_, row)) => row.push(at),
            None => rows.push((key, vec![at])),
        }
    }
    rows.into_iter().map(|(_, row)| row).collect()
}

/// What a GitHub trigger on one repository has in common with the others of its row: everything but `repo`.
fn group_key(trigger: &BotTrigger) -> Option<String> {
    if trigger.kind != TriggerKind::Github {
        return None;
    }
    read(trigger.filter.as_ref()?)?.repo?;
    let mut request = trigger.request();
    if let Some(Value::Object(fields)) = request.filter.as_mut() {
        fields.remove("repo");
    }
    serde_json::to_string(&request).ok()
}

/// The repositories of a row's triggers, in order.
pub fn repos_of<'a>(triggers: impl IntoIterator<Item = &'a BotTrigger>) -> Vec<String> {
    triggers
        .into_iter()
        .filter_map(|trigger| read(trigger.filter.as_ref()?)?.repo)
        .collect()
}

/// What to do with a GitHub trigger saved in the old shape.
#[derive(Debug, Clone, PartialEq)]
pub enum Upgrade {
    /// Save these in its place: the first replaces it, the others are added.
    Rewrite(Vec<BotTriggerRequest>),
    /// It can't run: the line its row shows.
    Never(&'static str),
}

/// The line under an old trigger waiting for PRs to open.
pub const NO_PR_OPENS: &str = "This trigger never runs. Nexus doesn't get PR opens from GitHub yet.";
/// The line under an old trigger waiting for issues to open.
pub const NO_ISSUE_OPENS: &str = "This trigger never runs. Nexus doesn't get issue opens from GitHub yet.";

/// How to fix `trigger` when it is a GitHub trigger in the old shape (`event`, `action`, `repositories`). None for
/// any other trigger, and for an old one whose event this app never offered.
pub fn upgrade(trigger: &BotTrigger) -> Option<Upgrade> {
    if trigger.kind != TriggerKind::Github {
        return None;
    }
    let fields = trigger.filter.as_ref()?.as_object()?;
    if fields.contains_key("kind") {
        return None;
    }
    let event = match fields.get("event")?.as_str()? {
        "check_run" => GithubEvent::CheckFails,
        "push" => GithubEvent::Push,
        "pull_request" => return Some(Upgrade::Never(NO_PR_OPENS)),
        "issues" => return Some(Upgrade::Never(NO_ISSUE_OPENS)),
        _ => return None,
    };
    let branch = fields.get("branch").and_then(Value::as_str).unwrap_or_default();
    let repos: Vec<&str> = fields
        .get("repositories")
        .and_then(Value::as_array)
        .map(|repos| {
            repos
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|repo| !repo.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let base = trigger.request();
    let one = |repo: Option<&str>| BotTriggerRequest {
        filter: Some(filter(event, branch, repo)),
        ..base.clone()
    };
    Some(Upgrade::Rewrite(if repos.is_empty() {
        vec![one(None)]
    } else {
        repos.into_iter().map(|repo| one(Some(repo))).collect()
    }))
}

#[cfg(test)]
#[path = "bot_github_tests.rs"]
mod tests;
