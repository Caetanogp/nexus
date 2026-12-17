//! The open session's plan accounts in the gauge's popover (`gauge.rs`): the account it runs on, what each account
//! has left and when it resets, and a pick that moves the session when its next turn starts (`wb_thread_update`'s
//! `account`). The turn in progress keeps its account: while a pick waits, the rows say "This turn" and "Next turn".
//! A click on the "This turn" account takes the pick back. An agent that keeps one account per session (Codex) shows
//! the rows with no pick. Design: Nexus page `pag_xvqg5JbdNLrU`. The workspace reads the session and sends the pick
//! (`usage_meter.rs`); this file builds the rows.

use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::gauge_popover::{PlanRow, RowEnd, click};
use nexus_workbench::event::SessionAgent;
use nexus_workbench::plans::{Limit, PlanUsage};

use super::Workspace;
use super::account_chip::account_choices;
use crate::pages::subscriptions;
use crate::palette::Palette;

/// What a row says beside its name while a pick waits for the next turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Chip {
    /// The account the turn in progress runs on.
    ThisTurn,
    /// The account the next turn starts on.
    NextTurn,
}

/// One account in the list.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Row<'a> {
    pub plan: &'a PlanUsage,
    /// The session runs on it, or will from its next turn: the check.
    pub checked: bool,
    pub chip: Option<Chip>,
}

/// The chip of account `id` in a session that runs on `running` and is picked for `picked`.
pub(super) fn chip_for(id: Option<&str>, running: Option<&str>, picked: Option<&str>) -> Option<Chip> {
    match () {
        _ if running == picked => None,
        _ if id == running => Some(Chip::ThisTurn),
        _ if id == picked => Some(Chip::NextTurn),
        _ => None,
    }
}

/// The rows for a session that runs on `running` (the live agent's account; the saved one when no agent runs) and is
/// picked for `picked` (the saved account). They differ only while a pick waits for the next turn.
pub(super) fn rows<'a>(choices: &[&'a PlanUsage], running: Option<&str>, picked: Option<&str>) -> Vec<Row<'a>> {
    choices
        .iter()
        .map(|plan| {
            let account = plan.account.as_deref();
            Row {
                plan,
                checked: account == picked,
                chip: chip_for(account, running, picked),
            }
        })
        .collect()
}

/// What a click on `row` sends as the session's account: an account id, or `""` for the agent's own login. None when the
/// row is the pick already. A click on the "This turn" row picks it back, which ends the wait.
pub(super) fn pick_for(row: &Row<'_>) -> Option<String> {
    (!row.checked).then(|| row.plan.account.clone().unwrap_or_default())
}

/// The line under an account's bars: when each limit resets (`Resets today at 3:50 PM`).
pub(super) fn reset_line<Tz: chrono::TimeZone>(limit: &Limit, now: i64, zone: &Tz) -> String
where
    Tz::Offset: std::fmt::Display,
{
    match limit.resets_at {
        Some(at) if at > now => format!("Resets {}", nexus_workbench::limit_stop::resets_on(at, now, zone)),
        Some(_) => "Resetting now".into(),
        None => "Reset not reported".into(),
    }
}

/// The two limits a row shows, the 5-hour and the week's, in that order.
fn row_limits(plan: &PlanUsage) -> impl Iterator<Item = &Limit> {
    ["Session", "Weekly"]
        .into_iter()
        .filter_map(|label| plan.limits.iter().find(|limit| limit.label == label))
}

/// The account list's facts for the open session: whose plans, which account runs now and which is picked, and
/// whether the agent can move a started session.
pub(super) struct Accounts<'a> {
    pub agent: SessionAgent,
    pub rows: Vec<Row<'a>>,
    pub moves: bool,
}

/// The accounts of a session on `agent` that runs on `running` and is picked for `picked`, out of `plans`: when two or
/// more of the agent's plan accounts are on this computer. None otherwise: the popover shows the one plan, as before.
pub(super) fn accounts<'a>(
    plans: &'a [PlanUsage],
    agent: SessionAgent,
    running: Option<&str>,
    picked: Option<&str>,
    moves: bool,
) -> Option<Accounts<'a>> {
    let choices = account_choices(plans, agent);
    (choices.len() >= 2).then(|| Accounts {
        agent,
        rows: rows(&choices, running, picked),
        moves,
    })
}

impl Accounts<'_> {
    /// The account the session moves to at its next turn, while a pick waits: its name.
    pub(super) fn waiting(&self) -> Option<String> {
        self.rows
            .iter()
            .find(|row| row.chip == Some(Chip::NextTurn))
            .map(|row| subscriptions::login_name(row.plan))
    }
}

/// The gauge's rows for the open session: one per account, with its limits, when each resets and what stands at its
/// end. A click on a row calls `Workspace::pick_session_account`. Then the switching setting, or, for an agent that keeps
/// its account, why there is no pick.
pub(super) fn plan_rows(
    accounts: &Accounts<'_>,
    now: i64,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> (Vec<PlanRow>, AnyElement) {
    let rows = accounts
        .rows
        .iter()
        .enumerate()
        .map(|(ix, row)| {
            let plan = row.plan;
            let resets: Vec<String> = row_limits(plan)
                .map(|limit| reset_line(limit, now, &chrono::Local))
                .collect();
            let end = match row.chip {
                Some(Chip::ThisTurn) => RowEnd::ThisTurn,
                Some(Chip::NextTurn) => RowEnd::NextTurn,
                None => RowEnd::Check(row.checked),
            };
            PlanRow {
                id: format!("usage-account-{ix}").into(),
                name: subscriptions::login_name(plan).into(),
                plan: Some(subscriptions::plan_name(plan).into()),
                hint: None,
                end,
                state: None,
                warn: false,
                off: false,
                dim: !accounts.moves && !row.checked,
                meters: super::account_chip::meters(plan),
                resets: (!resets.is_empty()).then(|| resets.join(" · ").into()),
                extra: None,
                click: pick_for(row).filter(|_| accounts.moves).map(|account| {
                    click(cx.listener(move |this, _, _, cx| this.pick_session_account(account.clone(), cx)))
                }),
            }
        })
        .collect();
    let vendor = subscriptions::vendor(accounts.agent);
    let after = if accounts.moves {
        super::account_chip::switching_row(
            "usage-meter-switching",
            accounts.agent,
            format!("All {vendor} sessions. Near a limit, a session moves to the account with the most left."),
            palette,
            cx,
        )
    } else {
        div()
            .px(px(10.))
            .text_size(px(12.))
            .line_height(px(17.))
            .text_color(palette.muted)
            .child(
                "This agent keeps one account for the whole session. Pick another for new sessions in the New \
                 session composer.",
            )
            .into_any_element()
    };
    (rows, after)
}

#[cfg(test)]
#[path = "session_accounts_tests.rs"]
mod tests;
