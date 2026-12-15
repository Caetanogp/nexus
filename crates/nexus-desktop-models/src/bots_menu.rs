//! The "…" menu on a bot, for its sidebar row and its page's head: which rows it offers, what a dimmed Resume says,
//! the new name a rename sends, and the delete confirm's text. Plain functions: the views draw what these decide.
//!
//! Who may change a bot: Gateway lists only the person's own personal bots and the organization's company bots, so a
//! personal bot in the list is always the person's. A company bot changes only for an owner or admin; Gateway refuses
//! anyone else with a 404. The person's Nexus can be paused, not renamed or deleted.

use nexus_client::bots::{Bot, BotOwnerKind, BotPauseReason, BotRunStatus};

/// The longest name the rename field takes, in characters.
pub const NAME_MAX: usize = 40;

/// One row of the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// Opens the bot's page. Only for a bot the person can't change.
    Open,
    Rename,
    Pause,
    Resume,
    /// Opens the confirm page.
    Delete,
}

/// A row, and the reason it is dimmed when it can't be used now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item {
    pub row: Row,
    pub blocked: Option<&'static str>,
}

impl Item {
    fn on(row: Row) -> Item {
        Item { row, blocked: None }
    }
}

/// The person may rename, pause and delete `bot`. `admin`: they are an owner or admin of the organization.
pub fn can_change(bot: &Bot, admin: bool) -> bool {
    match bot.owner_kind {
        BotOwnerKind::Person => true,
        BotOwnerKind::Company => admin,
        BotOwnerKind::Unknown => false,
    }
}

/// The menu's rows for `bot`, in groups with a divider between them. Empty: no "…" at all.
///
/// `in_head`: the menu in the bot page's head, where Pause stays a button of its own, so the menu leaves it out. A bot
/// the person can't change gets Open in its row, and nothing in the head, since its page is open already.
pub fn offer(bot: &Bot, admin: bool, in_head: bool) -> Vec<Vec<Item>> {
    if !can_change(bot, admin) {
        return if in_head {
            Vec::new()
        } else {
            vec![vec![Item::on(Row::Open)]]
        };
    }
    let mut change = Vec::new();
    if !bot.is_nexus() {
        change.push(Item::on(Row::Rename));
    }
    if !in_head {
        change.push(pause_item(bot));
    }
    let mut groups = Vec::new();
    if !change.is_empty() {
        groups.push(change);
    }
    if !bot.is_nexus() {
        groups.push(vec![Item::on(Row::Delete)]);
    }
    groups
}

/// Pause, or Resume for a paused bot. Resume is dimmed when only the system can lift the pause.
fn pause_item(bot: &Bot) -> Item {
    if !bot.paused {
        return Item::on(Row::Pause);
    }
    let reason = bot.paused_reason.unwrap_or(BotPauseReason::Unknown);
    Item {
        row: Row::Resume,
        blocked: resume_blocked(reason),
    }
}

/// Why Resume can't lift a pause with `reason`, or None when it can. Gateway refuses those with 409
/// `bot_system_pause`.
pub fn resume_blocked(reason: BotPauseReason) -> Option<&'static str> {
    match reason {
        BotPauseReason::Owner | BotPauseReason::Admin | BotPauseReason::Unknown => None,
        BotPauseReason::Quota => Some("It used its runs for this hour. It resumes by itself."),
        BotPauseReason::KillSwitch => Some("Bots are off in this organization."),
        BotPauseReason::OwnerLeft => Some("Its owner left the organization."),
        BotPauseReason::SourceRemoved => Some("The source of its trigger was removed."),
    }
}

/// The name a rename sends: the field's text trimmed and cut to [`NAME_MAX`]. None when it is empty or unchanged,
/// and the rename is dropped.
pub fn new_name(text: &str, old: &str) -> Option<String> {
    let name: String = text.trim().chars().take(NAME_MAX).collect();
    let name = name.trim_end();
    (!name.is_empty() && name != old).then(|| name.to_string())
}

/// The confirm page's title.
pub fn confirm_title(name: &str) -> String {
    format!("Delete \u{201c}{name}\u{201d}?")
}

/// The confirm page's text: what Delete does to `bot`, given its newest run's status.
///
/// Gateway's delete stops the bot's schedules and triggers and holds back its queued runs, but a run in progress goes
/// on until it ends. The bot is gone for every route, and no route brings it back. `org`: the organization's name, for
/// a company bot.
pub fn confirm_text(bot: &Bot, newest: Option<BotRunStatus>, org: Option<&str>) -> String {
    let company = bot.owner_kind == BotOwnerKind::Company;
    let lead = if company {
        format!("Everyone in {} loses this bot. ", org.unwrap_or("your organization"))
    } else {
        String::new()
    };
    let stop = match newest {
        Some(BotRunStatus::Running) => {
            "Its schedules and triggers stop, but the run in progress goes on until it ends."
        }
        Some(BotRunStatus::Queued) => "Its schedules and triggers stop, and its queued run won\u{2019}t start.",
        _ if company => "Its schedules and triggers stop, and nobody can open its chat, runs or memory.",
        _ => "Its schedules and triggers stop.",
    };
    let reach = match (company, newest) {
        (true, Some(BotRunStatus::Running | BotRunStatus::Queued)) => " Nobody can open its chat, runs or memory.",
        (true, _) => "",
        (false, _) => " You can no longer open its chat, runs or memory.",
    };
    format!("{lead}{stop}{reach} This can\u{2019}t be undone.")
}

#[cfg(test)]
#[path = "bots_menu_tests.rs"]
mod tests;
