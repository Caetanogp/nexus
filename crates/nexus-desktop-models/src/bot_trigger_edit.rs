//! A bot's Overview changes its saved triggers in place. [`draft_of`] fills the trigger form from one row of the list,
//! [`writes`] turns the form's requests into the writes that replace that row, and [`never_line`] says why a row can
//! never run. Plain functions; the page (`bots_overview.rs` in the pages crate) calls them, and
//! [`crate::bots::Bots::write_triggers`] sends the writes as one batch.

use nexus_client::bot_triggers::{BotTrigger, BotTriggerRequest, TriggerKind};
use serde_json::Value;

use crate::bot_github::{Upgrade, read, repos_of, upgrade};
use crate::bot_schedule::ScheduleDraft;
use crate::bots_triggers::TriggerDraft;

/// One write of [`crate::bots::Bots::write_triggers`].
#[derive(Debug, Clone, PartialEq)]
pub enum TriggerWrite {
    /// Replace trigger `.0`.
    Put(String, BotTriggerRequest),
    /// Add a trigger.
    Post(BotTriggerRequest),
    /// Delete trigger `.0`.
    Delete(String),
}

/// The line under a webhook trigger: Gateway has no inbound URL, so nothing can call it.
pub const WEBHOOK_NEVER: &str = "This trigger never runs. Nexus doesn't take webhook calls yet.";
/// The line under a trigger that runs only by hand: messaging the bot is how.
pub const MANUAL_NEVER: &str = "This trigger never runs. Message the bot to run it by hand.";
/// The line under a mention trigger: a Slack trigger is what wakes on an @-mention.
pub const MENTION_NEVER: &str = "This trigger never runs. Use a Slack trigger on @-mentions.";

/// Why `trigger` can never run, as the red line under its row; None when it can. Such a row keeps its switch and its
/// Delete, and does not open.
pub fn never_line(trigger: &BotTrigger) -> Option<&'static str> {
    match trigger.kind {
        TriggerKind::Webhook => Some(WEBHOOK_NEVER),
        TriggerKind::Manual => Some(MANUAL_NEVER),
        TriggerKind::Mention => Some(MENTION_NEVER),
        _ => match upgrade(trigger) {
            Some(Upgrade::Never(line)) => Some(line),
            _ => None,
        },
    }
}

/// The trigger form for one row: `group` is one trigger, or the GitHub triggers that differ only in repository
/// ([`crate::bot_github::groups`]). A GitHub row on exactly `every` (the repositories of the projects the bot works in)
/// reads as "every repository it works in". None for a row the form can't show: a kind the Add menu does not offer, or
/// a filter in another shape.
pub fn draft_of(group: &[BotTrigger], every: &[String]) -> Option<TriggerDraft> {
    let first = group.first()?;
    let prompt = first.prompt.clone();
    match first.kind {
        TriggerKind::Time => Some(TriggerDraft::Schedule {
            schedule: ScheduleDraft::from_schedule(first.schedule.as_ref()?),
            prompt,
        }),
        TriggerKind::Github => {
            let watch = read(first.filter.as_ref()?)?;
            let mut repos = repos_of(group);
            if same_repos(&repos, every) {
                repos.clear();
            }
            Some(TriggerDraft::Github {
                event: watch.event,
                branch: watch.branch,
                repos,
                prompt,
            })
        }
        TriggerKind::Slack => {
            let fields = first.filter.as_ref()?.as_object()?;
            if fields.len() != 1 {
                return None;
            }
            let channel = fields.get("channel")?.as_str()?.to_string();
            Some(TriggerDraft::Slack { channel, prompt })
        }
        _ => None,
    }
}

/// Whether `repos` names the same repositories as `every`, in any order. Never for none.
fn same_repos(repos: &[String], every: &[String]) -> bool {
    !repos.is_empty() && repos.len() == every.len() && repos.iter().all(|repo| every.contains(repo))
}

/// The writes that make `group` (one row's saved triggers) into `requests` (the form's, one per repository), per
/// repository: a saved trigger on a repository the form keeps is replaced, a new repository is added, and a saved
/// trigger on a repository the form dropped is deleted. A schedule or a Slack trigger has no repository, so its one
/// trigger is replaced. Each write keeps the settings the form does not show (its switch, its reports, its limits) from
/// the trigger it replaces, or from the row's first trigger for one it adds.
pub fn writes(group: &[BotTrigger], requests: Vec<BotTriggerRequest>) -> Vec<TriggerWrite> {
    let mut left: Vec<&BotTrigger> = group.iter().collect();
    let mut puts = Vec::new();
    let mut posts = Vec::new();
    for request in requests {
        let repo = repo_of(request.filter.as_ref());
        match left.iter().position(|old| repo_of(old.filter.as_ref()) == repo) {
            Some(at) => {
                let old = left.remove(at);
                puts.push(TriggerWrite::Put(old.id.clone(), over(Some(old), request)));
            }
            None => posts.push(TriggerWrite::Post(over(group.first(), request))),
        }
    }
    puts.into_iter()
        .chain(posts)
        .chain(left.into_iter().map(|old| TriggerWrite::Delete(old.id.clone())))
        .collect()
}

/// `request`'s kind, prompt, schedule and filter, with `old`'s other settings.
fn over(old: Option<&BotTrigger>, request: BotTriggerRequest) -> BotTriggerRequest {
    match old {
        Some(old) => BotTriggerRequest {
            kind: request.kind,
            prompt: request.prompt,
            schedule: request.schedule,
            filter: request.filter,
            ..old.request()
        },
        None => request,
    }
}

/// A filter's `repo`, None for any repository or none at all.
fn repo_of(filter: Option<&Value>) -> Option<&str> {
    filter?.get("repo")?.as_str()
}

#[cfg(test)]
#[path = "bot_trigger_edit_tests.rs"]
mod tests;
