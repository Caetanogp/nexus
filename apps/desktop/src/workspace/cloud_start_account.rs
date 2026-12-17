//! The Claude account a new cloud session starts on: the one new sessions here start on (Agents and plans' Active
//! account), so nothing about Cloud is picked apart. An account with no cloud approval yet gets it at Send: the browser
//! opens, a card stands in the composer's place, and the message goes out once the person approves (design: page
//! `pag_XCayg1FnmUri`, boards S1 to S3). Set up in the plan chip's menu asks for it too (`cloud_ready.rs`).

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::allowance::{Login, plan_for};
use nexus_workbench::event::{SessionAgent, Via};

use super::cloud_view::{card, note_line, title_line};
use super::plan_probe::Reading;
use super::{View, Workspace};
use crate::cloud::CloudAccount;
use crate::pages::subscriptions::cloud_step::{Approved, StartApproval, Step};
use crate::pages::ui;
use crate::palette::Palette;

/// What a start says while this computer's Claude accounts are not read yet.
pub(super) const READING: &str = "Reading your Claude accounts…";

/// The account a new cloud session starts on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum StartOn {
    /// It works on Cloud: the saved account's id, or None for the one every machine gets.
    Ready(Option<String>),
    /// It has no cloud approval yet: the plan account (None: Claude Code's own login), and its email.
    Ask {
        account: Option<String>,
        email: Option<String>,
    },
    /// This computer's accounts are not read yet.
    Reading,
    /// No Claude account here, and none saved for Cloud.
    Missing,
}

/// The account a new cloud session starts on, from the saved approvals and this computer's plans: the Active one, as
/// the plan chip picks it. With no Claude account signed in here, an approval saved before still starts it.
pub(super) fn resolve(saved: &CloudAccount, plans: Option<&Reading>, waiting: bool) -> StartOn {
    let active = match plans {
        None => return StartOn::Reading,
        Some(Ok(plans)) => plan_for(plans, SessionAgent::Claude, Login::NewSession, None),
        Some(Err(_)) => None,
    };
    let Some(active) = active else {
        if waiting {
            return StartOn::Reading;
        }
        if saved.claude.connected {
            return StartOn::Ready(None);
        }
        return match saved.claude_accounts.first() {
            Some(extra) => StartOn::Ready(Some(extra.id.clone())),
            None => StartOn::Missing,
        };
    };
    let ask = || StartOn::Ask {
        account: active.account.clone(),
        email: active.email.clone(),
    };
    match &active.account {
        None if saved.claude.connected => StartOn::Ready(None),
        None => ask(),
        local => saved
            .claude_accounts
            .iter()
            .find(|extra| extra.local == *local)
            .map_or_else(ask, |extra| StartOn::Ready(Some(extra.id.clone()))),
    }
}

/// The account of the New session form's cloud start; None when no Claude plan pays it.
pub(super) fn of(workspace: &Workspace, saved: &CloudAccount) -> Option<StartOn> {
    let form = &workspace.code_form;
    if form.agent != SessionAgent::Claude || form.effective_via() != Via::Subscription {
        return None;
    }
    let waiting = workspace.plan_probe.waiting().contains(&SessionAgent::Claude);
    Some(resolve(saved, workspace.plan_probe.local_reading(), waiting))
}

/// Who asked for an approval.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Asked {
    /// A start at Send: the card stands in the composer's place, and the message goes out once approved.
    Start,
    /// Set up in New session's gauge: the row waits instead of the card, and new sessions start on the account once
    /// approved.
    SetUp,
    /// Set up in a bot's gauge: the bot's row waits. New sessions keep their account, and nothing is sent.
    Bot,
}

/// The approval a held start waits for. Dropping it cancels the approval.
pub(super) struct Held {
    pub(super) approval: Entity<StartApproval>,
    asked: Asked,
    _approved: Subscription,
    _drawn: Subscription,
}

/// Asks for the approval of `account`. On a start the composer keeps its text, and sends it once approved; with no
/// text, nothing is sent.
pub(super) fn hold(
    workspace: &mut Workspace,
    account: Option<String>,
    email: Option<String>,
    asked: Asked,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let picks = account.clone();
    let approval = cx.new(|cx| StartApproval::start(account, email, cx));
    let approved = cx.subscribe_in(&approval, window, move |this, _, approved: &Approved, window, cx| {
        this.cloud_ui.approval = None;
        this.cloud_account_read(Ok(approved.0.clone()), window, cx);
        if asked == Asked::SetUp && !this.is_active_account(picks.as_deref()) {
            this.pick_account(picks.clone(), cx);
        }
        // Only from the New session it was held in, still on Cloud, with a message to send.
        let message = !this.composer.text.read(cx).value().trim().is_empty();
        if asked != Asked::Bot && message && matches!(this.view, View::NewCode) && this.cloud_ui.on {
            this.submit(window, cx);
        }
        cx.notify();
    });
    let drawn = cx.observe(&approval, |_, _, cx| cx.notify());
    workspace.cloud_ui.approval = Some(Held {
        approval,
        asked,
        _approved: approved,
        _drawn: drawn,
    });
    cx.notify();
}

/// The card's second line while the browser waits for the person. `sends`: a message waits to go out.
fn waiting_line(email: Option<&str>, sends: bool) -> String {
    let who = email.map(|email| format!(" as {email}")).unwrap_or_default();
    let then = if sends {
        " The session starts as soon as you approve."
    } else {
        ""
    };
    format!("Approve{who} in the browser that opened. You do this once a year for each account.{then}")
}

/// The card in the composer's place while a start waits for its account's approval.
pub(super) fn render(workspace: &Workspace, palette: Palette, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let held = workspace.cloud_ui.approval.as_ref()?;
    let approving = &held.approval.read(cx).approving;
    let message = workspace.composer.text.read(cx).value().trim().to_string();
    let sends = !message.is_empty();
    let failed = matches!(approving.step, Step::Failed(_));
    // Set up's row in New session's gauge waits in its place; the card shows only when it fails. A bot's row says
    // all of it on the bot's page.
    match held.asked {
        Asked::Bot => return None,
        Asked::SetUp if !sends && !failed => return None,
        _ => {}
    }
    let (title, detail) = match &approving.step {
        Step::Waiting => (
            "Approve Claude for cloud sessions",
            waiting_line(approving.email.as_deref(), sends),
        ),
        Step::Saving => ("Approve Claude for cloud sessions", "Saving the approval…".into()),
        Step::Failed(why) if sends => (
            "Nothing was sent",
            format!("{why} Try again, or run this session on this computer."),
        ),
        Step::Failed(why) => (
            "Claude isn't allowed on Cloud yet",
            format!("{why} Try again, or run this session on this computer."),
        ),
    };
    let saving = approving.step == Step::Saving;
    let link = approving.link.clone().filter(|_| approving.step == Step::Waiting);
    let again = held.approval.clone();
    let buttons = h_flex()
        .gap(px(8.))
        .child(
            ui::button("cloud-approve-cancel", "Cancel", palette).on_click(cx.listener(|this, _, window, cx| {
                this.cloud_ui.approval = None;
                this.focus_composer(window, cx);
                cx.notify();
            })),
        )
        .child(div().flex_1())
        .child(
            ui::button("cloud-run-here", "Run on this computer", palette)
                .on_click(cx.listener(|this, _, _, cx| this.leave_cloud(cx))),
        )
        .children(link.map(|link| {
            ui::button("cloud-approve-open", "Open the browser again", palette)
                .on_click(move |_, _, cx| crate::external_link::open(&link, cx))
        }))
        .when(failed, |row| {
            row.child(
                ui::primary_button("cloud-approve-again", "Try again", palette)
                    .on_click(move |_, _, cx| again.update(cx, |approval, cx| approval.again(cx))),
            )
        });
    Some(
        card(palette)
            .debug_selector(|| "cloud-approve-card".into())
            .when(!message.is_empty(), |card| {
                card.child(
                    v_flex()
                        .gap(px(2.))
                        .pb(px(10.))
                        .border_b_1()
                        .border_color(palette.border)
                        .child(div().text_size(px(14.)).line_clamp(3).child(message))
                        .child(note_line("Sends when Claude is allowed on Cloud", palette).text_size(px(12.))),
                )
            })
            .child(
                v_flex()
                    .gap(px(2.))
                    .child(title_line(title, palette))
                    .child(note_line(detail, palette)),
            )
            .when(!saving, |card| card.child(buttons))
            .into_any_element(),
    )
}

#[cfg(test)]
#[path = "cloud_start_account_tests.rs"]
mod tests;
