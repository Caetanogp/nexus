//! An @-mention of a bot in the Gateway chat, while the window shows bots (`ChatChoices::bots`): `@name text` sends
//! `text` to that bot's session instead of the chat, and the answer is the run's card, drawn as the chat draws any
//! answer.
//!
//! The pure half lives here: reading the mention, finding the bot, drawing the card and knowing when a run has
//! settled. [`super::Gateway::ask`] does the round trip.

use nexus_client::bot_sessions::{CardRole, RunCard};
use nexus_client::bots::{Bot, BotRunStatus};

/// How often the card is read again while its run has not settled.
pub const POLL: std::time::Duration = std::time::Duration::from_secs(3);
/// How long the chat waits for a run to settle before it leaves the card as it last read.
pub const WAIT: std::time::Duration = std::time::Duration::from_secs(15 * 60);

/// `@name text`: the name and the text, when the prompt starts with a mention and says something after it.
pub fn parse(prompt: &str) -> Option<(&str, &str)> {
    let rest = prompt.trim_start().strip_prefix('@')?;
    let end = rest.find(char::is_whitespace)?;
    let (name, text) = (&rest[..end], rest[end..].trim());
    (!name.is_empty() && !text.is_empty()).then_some((name, text))
}

/// A name as a mention spells it: lowercase, letters and digits only.
fn handle(name: &str) -> String {
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .flat_map(char::to_lowercase)
        .collect()
}

/// The bot `name` mentions: `nexus` is the person's own Nexus; any other name matches a bot's name, ignoring case,
/// spaces and punctuation. None when no bot or more than one bot matches.
pub fn find<'a>(bots: &'a [Bot], name: &str) -> Option<&'a Bot> {
    let wanted = handle(name);
    if wanted.is_empty() {
        return None;
    }
    if wanted == "nexus"
        && let Some(nexus) = bots.iter().find(|bot| bot.is_nexus())
    {
        return Some(nexus);
    }
    let mut matches = bots.iter().filter(|bot| !bot.is_nexus() && handle(&bot.name) == wanted);
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

/// Whether the run will not change by itself any more: ended, or waiting for its owner.
pub fn settled(status: BotRunStatus) -> bool {
    !matches!(status, BotRunStatus::Queued | BotRunStatus::Running)
}

fn status_label(status: BotRunStatus) -> &'static str {
    match status {
        BotRunStatus::Queued => "Queued",
        BotRunStatus::Running => "Running",
        BotRunStatus::Done => "Done",
        BotRunStatus::Failed => "Failed",
        BotRunStatus::NeedsDecision => "Needs your decision",
        BotRunStatus::Cancelled => "Cancelled",
        BotRunStatus::Expired => "Expired",
        BotRunStatus::Unknown => "Unknown",
    }
}

/// The run card as the chat's Markdown: who and where it stands, the outcome line, and every session it started.
pub fn card_markdown(bot: &str, card: &RunCard) -> String {
    let run = &card.run;
    let mut text = format!("**@{bot}** · run `{}` · {}", run.id, status_label(run.status));
    if run.read_only {
        text.push_str(" · read-only");
    }
    match run.outcome_line.as_deref().filter(|line| !line.trim().is_empty()) {
        Some(line) => text.push_str(&format!("\n\n{line}")),
        None if !settled(run.status) => text.push_str("\n\nWorking on it."),
        None => {}
    }
    let sessions: Vec<String> = card
        .sessions
        .iter()
        .map(|session| match (session.role, session.attempt) {
            (CardRole::Run, Some(attempt)) if attempt > 1 => format!("`{}` (attempt {attempt})", session.id),
            (CardRole::Worker, _) => format!("`{}` (worker)", session.id),
            _ => format!("`{}`", session.id),
        })
        .collect();
    if !sessions.is_empty() {
        text.push_str(&format!("\n\nSessions: {}", sessions.join(", ")));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn bot(id: &str, name: &str, kind: &str) -> Bot {
        nexus_client::bots::read_bot(&json!({ "id": id, "name": name, "kind": kind })).expect("a bot")
    }

    fn card(status: &str, outcome: Option<&str>, sessions: serde_json::Value) -> RunCard {
        nexus_client::bot_sessions::read_card(&json!({
            "id": "brun_1", "botId": "bot_1", "status": status, "queuedAt": "2026-12-10T12:00:00Z",
            "outcomeLine": outcome, "sessions": sessions
        }))
        .expect("a card")
    }

    #[test]
    fn a_mention_is_a_name_then_something_to_say() {
        assert_eq!(parse("@builder fix the build"), Some(("builder", "fix the build")));
        assert_eq!(parse("  @nexus   plan the week \n"), Some(("nexus", "plan the week")));
        assert_eq!(parse("@builder"), None);
        assert_eq!(parse("@builder   "), None);
        assert_eq!(parse("@ hello"), None);
        assert_eq!(parse("hello @builder fix it"), None);
        assert_eq!(parse("email me at a@b.c"), None);
    }

    #[test]
    fn a_mention_finds_one_bot_by_its_name_or_nexus() {
        let bots = [
            bot("bot_n", "Nexus", "nexus"),
            bot("bot_1", "CI Fixer", "custom"),
            bot("bot_2", "Triage", "custom"),
            bot("bot_3", "triage", "custom"),
        ];
        assert_eq!(find(&bots, "nexus").map(|bot| bot.id.as_str()), Some("bot_n"));
        assert_eq!(find(&bots, "ci-fixer").map(|bot| bot.id.as_str()), Some("bot_1"));
        assert_eq!(find(&bots, "CIFixer").map(|bot| bot.id.as_str()), Some("bot_1"));
        assert_eq!(find(&bots, "triage"), None, "two bots answer to it");
        assert_eq!(find(&bots, "nobody"), None);
        assert_eq!(find(&bots, "--"), None);
    }

    #[test]
    fn the_card_says_where_the_run_stands_and_links_its_sessions() {
        let queued = card("queued", None, json!([]));
        assert!(!settled(queued.run.status));
        assert_eq!(
            card_markdown("Builder", &queued),
            "**@Builder** · run `brun_1` · Queued\n\nWorking on it."
        );
        let done = card(
            "done",
            Some("fixed the flaky test"),
            json!([
                { "id": "cs_1", "role": "run", "attempt": 1 },
                { "id": "cs_2", "role": "run", "attempt": 2 },
                { "id": "cs_w", "role": "worker" }
            ]),
        );
        assert!(settled(done.run.status));
        assert_eq!(
            card_markdown("Builder", &done),
            "**@Builder** · run `brun_1` · Done\n\nfixed the flaky test\n\n\
             Sessions: `cs_1`, `cs_2` (attempt 2), `cs_w` (worker)"
        );
        assert!(settled(card("needs_decision", None, json!([])).run.status));
        assert_eq!(
            card_markdown("Builder", &card("failed", None, json!([]))),
            "**@Builder** · run `brun_1` · Failed"
        );
    }
}
