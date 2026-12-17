//! The open session's plan accounts in the usage popover (`usage_meter.rs`): the account it runs on, what each account
//! has left and when it resets, and a pick that moves the session when its next turn starts (`wb_thread_update`'s
//! `account`). The turn in progress keeps its account: while a pick waits, the rows say "This turn" and "Next turn".
//! A click on the "This turn" account takes the pick back. An agent that keeps one account per session (Codex) shows
//! the rows with no pick. Design: Nexus page `pag_xvqg5JbdNLrU`. The workspace reads the session and sends the pick
//! (`usage_meter.rs`); this file builds and draws the rows.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::event::SessionAgent;
use nexus_workbench::plans::{Limit, PlanUsage};

use super::Workspace;
use super::account_chip::account_choices;
use crate::motion;
use crate::pages::subscriptions::{self, LOW_LEFT};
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

/// The popover's account section: "This session runs on", a row per account, then the switching setting (or, for an
/// agent that keeps its account, why there is no pick). A click on a row calls `Workspace::pick_session_account`.
pub(super) fn render(accounts: &Accounts<'_>, now: i64, palette: Palette, cx: &mut Context<Workspace>) -> AnyElement {
    let rows: Vec<AnyElement> = accounts
        .rows
        .iter()
        .enumerate()
        .map(|(ix, row)| {
            let element = account_row(ix, row, accounts.moves, now, palette);
            match pick_for(row).filter(|_| accounts.moves) {
                Some(account) => element
                    .cursor_pointer()
                    .hover(|style| super::menu_item_hover(style, palette))
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_session_account(account.clone(), cx)))
                    .into_any_element(),
                None => element.into_any_element(),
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
        quiet(
            "This agent keeps one account for the whole session. Pick another for new sessions in the New \
                 session composer.",
            palette,
        )
        .px(px(4.))
        .into_any_element()
    };
    v_flex()
        .gap(px(12.))
        .child(
            div()
                .px(px(4.))
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child("This session runs on"),
        )
        .child(v_flex().mx(px(-4.)).gap(px(2.)).children(rows))
        .child(after)
        .into_any_element()
}

/// Row `ix`'s chip. It fades in over `UI` when a pick starts to wait (`motion::fade_in`); the row redraws without it
/// once the pick applies.
pub(super) fn side_chip(ix: usize, chip: Chip, palette: Palette) -> AnyElement {
    let (text, color) = match chip {
        Chip::ThisTurn => ("This turn", palette.muted),
        Chip::NextTurn => ("Next turn", palette.foreground),
    };
    let chip = div()
        .flex_none()
        .px(px(6.))
        .rounded_full()
        .border_1()
        .border_color(palette.border)
        .text_size(px(11.))
        .text_color(color)
        .child(text);
    motion::fade_in(chip, SharedString::from(format!("usage-account-chip-{ix}-{text}"))).into_any_element()
}

/// One account: its name, its plan or chip, the check; then its 5-hour and weekly bars and when each resets.
fn account_row(ix: usize, row: &Row<'_>, moves: bool, now: i64, palette: Palette) -> Stateful<Div> {
    let plan = row.plan;
    let limits: Vec<&Limit> = row_limits(plan).collect();
    let chip = row.chip.map(|chip| side_chip(ix, chip, palette));
    let side = chip.unwrap_or_else(|| {
        div()
            .flex_none()
            .text_size(px(12.))
            .text_color(palette.muted)
            .child(subscriptions::plan_name(plan))
            .into_any_element()
    });
    let check = div().flex_none().size(px(14.)).when(row.checked, |slot| {
        slot.child(
            gpui_kit::component::Icon::new(gpui_kit::assets::IconName::Check)
                .size(px(14.))
                .text_color(palette.foreground),
        )
    });
    v_flex()
        .id(SharedString::from(format!("usage-account-{ix}")))
        .w_full()
        .px(px(8.))
        .py(px(6.))
        .gap(px(6.))
        .rounded(px(8.))
        .when(!moves && !row.checked, |row| row.opacity(0.5))
        .child(
            h_flex()
                .gap(px(8.))
                .text_size(px(13.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(subscriptions::login_name(plan)),
                )
                .child(side)
                .child(check),
        )
        .when(!limits.is_empty(), |row| {
            row.child(
                h_flex()
                    .gap(px(12.))
                    .children(limits.iter().map(|limit| meter(limit, palette))),
            )
            .child(
                h_flex()
                    .gap(px(12.))
                    .text_size(px(11.5))
                    .text_color(palette.muted)
                    .children(limits.iter().map(|limit| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(reset_line(limit, now, &chrono::Local))
                    })),
            )
        })
}

/// A limit's name and share used over a thin bar of what is used; amber when little is left.
fn meter(limit: &Limit, palette: Palette) -> Div {
    let used = subscriptions::used_pct(limit);
    let left = 100 - used;
    let color = if left <= LOW_LEFT {
        palette.warning
    } else {
        palette.muted
    };
    let name = if limit.label == "Session" { "5-hour" } else { "Weekly" };
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(4.))
        .child(
            h_flex()
                .justify_between()
                .gap(px(6.))
                .text_size(px(11.5))
                .text_color(palette.muted)
                .child(name)
                .child(div().text_color(color).child(format!("{used}% used"))),
        )
        .child(
            div().h(px(3.)).w_full().rounded(px(1.5)).bg(palette.selected).child(
                div()
                    .h_full()
                    .rounded(px(1.5))
                    .w(relative((used as f32 / 100.).clamp(0.02, 1.)))
                    .bg(color),
            ),
        )
}

fn quiet(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(palette.muted)
        .child(text.into())
}

#[cfg(test)]
#[path = "session_accounts_tests.rs"]
mod tests;
