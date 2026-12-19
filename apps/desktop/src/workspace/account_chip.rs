//! The plan accounts new sessions start on, as rows in the gauge's popover (`gauge.rs`): which of the agent's plan
//! accounts new sessions start on, what each has left, and whether sessions move to another account near a limit.
//! A pick saves the agent's account, as the Settings radio does; running sessions keep theirs. The rows show for any
//! agent with two or more signed-in accounts, so an agent that gains accounts gets them with no change here. A new
//! cloud session paid by the Claude plan gets the same rows, with each account's cloud state (`cloud_ready.rs`).

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::gauge_popover::{Meter, PlanRow, RowEnd, click};
use nexus_workbench::event::{SessionAgent, Via};
use nexus_workbench::plans::{Limit, PlanUsage};

use super::cloud_ready::{self, OnCloud};
use super::overlay::OverlaySlot as _;
use super::{Workspace, menu_item_hover};
use crate::pages::subscriptions::{self, LOW_LEFT};
use crate::palette::Palette;

/// The accounts the chip offers: the agent's signed-in logins, one per email. Of two folders signed in to one
/// email, the one new sessions start on stays, so the menu always checks a row.
pub(super) fn account_choices(plans: &[PlanUsage], agent: SessionAgent) -> Vec<&PlanUsage> {
    let mut choices: Vec<&PlanUsage> = Vec::new();
    for plan in plans.iter().filter(|plan| plan.agent == agent && plan.signed_in) {
        let same = |seen: &&PlanUsage| match (&seen.email, &plan.email) {
            (Some(seen), Some(email)) => seen.eq_ignore_ascii_case(email),
            _ => false,
        };
        match choices.iter().position(same) {
            Some(at) if plan.active => choices[at] = plan,
            Some(_) => {}
            None => choices.push(plan),
        }
    }
    choices
}

/// The account after the one the chip shows, wrapping round: what Next account picks. The chip shows the active one,
/// else the first. None with fewer than two.
pub(super) fn next_account(choices: &[&PlanUsage]) -> Option<Option<String>> {
    if choices.len() < 2 {
        return None;
    }
    let at = choices.iter().position(|plan| plan.active).unwrap_or(0) + 1;
    Some(choices[at % choices.len()].account.clone())
}

/// The two limits a row shows: the session's and the week's.
fn row_limits(plan: &PlanUsage) -> impl Iterator<Item = &Limit> {
    ["Session", "Weekly"]
        .into_iter()
        .filter_map(|label| plan.limits.iter().find(|limit| limit.label == label))
}

impl Workspace {
    /// The chip's accounts: the session pays with the person's plan, here or on Cloud, and the agent has two or more.
    /// On Cloud, one account with no cloud approval yet shows the chip too, so its Set up is one click away.
    pub(super) fn chip_accounts(&self) -> Vec<&PlanUsage> {
        let agent = self.code_form.agent;
        let cloud = cloud_ready::cloud_setup(self);
        let here = self.harness_machine().is_none() && (!self.cloud_ui.on || cloud.is_some());
        let has_accounts = nexus_workbench::harness::harness(agent).accounts().is_some();
        if !here || !has_accounts || self.code_form.effective_via() != Via::Subscription {
            return vec![];
        }
        let Some(plans) = self.plan_probe.plans() else {
            return vec![];
        };
        let choices = account_choices(plans, agent);
        let not_set_up = |setup| {
            choices
                .iter()
                .any(|plan| !cloud_ready::works_on_cloud(setup, plan.account.as_deref()))
        };
        if choices.len() > 1 || cloud.is_some_and(not_set_up) {
            choices
        } else {
            vec![]
        }
    }

    /// Whether new sessions of the form's agent start on plan account `account` already.
    pub(super) fn is_active_account(&self, account: Option<&str>) -> bool {
        let agent = self.code_form.agent;
        self.plan_probe.plans().is_some_and(|plans| {
            account_choices(plans, agent)
                .iter()
                .any(|plan| plan.active && plan.account.as_deref() == account)
        })
    }

    /// The gauge's rows for a new session: one per account, checked where new sessions start. On Cloud, an account
    /// with no cloud approval yet is greyed out, with Set up in the check's place, or a turning mark while its approval
    /// waits. The checked row adds its reset times, and a plan's own extras (Codex's banked resets, rule M11).
    pub(super) fn new_session_rows(&self, cx: &mut Context<Self>) -> Vec<PlanRow> {
        let cloud = cloud_ready::cloud_setup(self);
        let held = cloud_ready::held(self, cx);
        let now = crate::code::now_ms();
        self.chip_accounts()
            .into_iter()
            .enumerate()
            .map(|(ix, plan)| {
                // `held` is the approval waiting now; each row compares its own account with it.
                let held = held.as_ref().map(|(account, failed)| (account.as_deref(), *failed));
                let on_cloud = cloud.map(|setup| cloud_ready::on_cloud(setup, plan, held));
                let end = match on_cloud {
                    Some(OnCloud::NotSetUp) => {
                        let plan = plan.clone();
                        RowEnd::SetUp(click(cx.listener(move |this, _, window, cx| {
                            cloud_ready::set_up(this, &plan, window, cx)
                        })))
                    }
                    Some(OnCloud::SettingUp) => RowEnd::SettingUp,
                    _ => RowEnd::Check(plan.active),
                };
                let state = match on_cloud {
                    Some(OnCloud::NotSetUp) => Some("Not set up on Cloud".into()),
                    Some(OnCloud::SettingUp) => Some("Approve in your browser…".into()),
                    _ => None,
                };
                let off = on_cloud.is_some_and(|on| on != OnCloud::Ready);
                let account = plan.account.clone();
                PlanRow {
                    id: format!("launch-account-{ix}").into(),
                    name: subscriptions::login_name(plan).into(),
                    plan: Some(subscriptions::plan_name(plan).into()),
                    hint: None,
                    end,
                    state,
                    off,
                    dim: false,
                    meters: meters(plan),
                    resets: plan.active.then(|| resets_line(plan, now)).flatten().map(Into::into),
                    extra: self.banked_extra(plan, cx),
                    click: (!off)
                        .then(|| click(cx.listener(move |this, _, _, cx| this.pick_account(account.clone(), cx)))),
                }
            })
            .collect()
    }

    /// Next account's key: new sessions start on the account after the active one, saved as a pick in the menu.
    pub(super) fn next_account(&mut self, cx: &mut Context<Self>) {
        // On Cloud, only to an account that works there.
        let cloud = cloud_ready::cloud_setup(self);
        let accounts: Vec<_> = self
            .chip_accounts()
            .into_iter()
            .filter(|plan| cloud.is_none_or(|setup| cloud_ready::works_on_cloud(setup, plan.account.as_deref())))
            .collect();
        if let Some(account) = next_account(&accounts) {
            self.pick_account(account, cx);
        }
    }

    /// New sessions of the form's agent start on `account`. The check moves at once; the save follows, and a failed
    /// save reads the accounts again, so the menu never shows a pick that did not stick.
    pub(super) fn pick_account(&mut self, account: Option<String>, cx: &mut Context<Self>) {
        let agent = self.code_form.agent;
        self.overlay.close_gauge();
        if let Some(plans) = self.plan_probe.plans_mut() {
            for plan in plans.iter_mut().filter(|plan| plan.agent == agent) {
                plan.active = plan.account == account;
            }
        }
        let saving = subscriptions::pick(agent, account, cx.background_executor());
        cx.spawn(async move |this, cx| {
            let saved = saving.await;
            let applied = this.update(cx, |this, cx| {
                match saved {
                    Ok(settings) => {
                        this.settings_saved(&settings);
                        this.recheck_readiness(cx);
                    }
                    Err(error) => {
                        this.composer.pass_note(error, cx);
                        this.plan_probe.forget();
                        this.probe_plans(cx);
                    }
                }
                cx.notify();
            });
            if let Err(error) = applied {
                eprintln!("nexus-desktop-gpui: account chip: the window closed while the pick saved: {error}");
            }
        })
        .detach();
        cx.notify();
    }

    /// Whether sessions of `agent` move to the account with the most left near a limit. The switch moves at once, and
    /// moves back when the save fails.
    fn set_account_switching(&mut self, agent: SessionAgent, on: bool, cx: &mut Context<Self>) {
        subscriptions::note_switching(agent, on);
        let saving = subscriptions::set_switching(agent, on, cx.background_executor());
        cx.spawn(async move |this, cx| {
            let saved = saving.await;
            let applied = this.update(cx, |this, cx| {
                match saved {
                    Ok(settings) => this.settings_saved(&settings),
                    Err(error) => {
                        subscriptions::note_switching(agent, !on);
                        this.composer.pass_note(error, cx);
                    }
                }
                cx.notify();
            });
            if let Err(error) = applied {
                eprintln!("nexus-desktop-gpui: account chip: the window closed while switching saved: {error}");
            }
        })
        .detach();
        cx.notify();
    }
}

/// "Switch accounts automatically" for `agent`'s sessions, with `caption` under it. The whole row toggles: a bigger
/// target than the switch alone. The New session account menu and the open session's usage popover share it.
pub(super) fn switching_row(
    id: &'static str,
    agent: SessionAgent,
    caption: String,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let switching = subscriptions::switching(agent);
    h_flex()
        .id(id)
        .w_full()
        .px(px(10.))
        .py(px(6.))
        .gap(px(12.))
        .rounded(px(8.))
        .cursor_pointer()
        .hover(|style| menu_item_hover(style, palette))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().text_size(px(13.5)).child("Switch accounts automatically"))
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(palette.muted)
                        .child(caption),
                ),
        )
        .child(crate::pages::ui::switch(
            SharedString::from(format!("{id}-switch")),
            switching,
            false,
            palette,
        ))
        .on_click(cx.listener(move |this, _, _, cx| this.set_account_switching(agent, !switching, cx)))
        .into_any_element()
}

/// A row's meters: what its session and its week have used, amber when little is left.
pub(super) fn meters(plan: &PlanUsage) -> Vec<Meter> {
    row_limits(plan)
        .map(|limit| {
            let used = subscriptions::used_pct(limit);
            Meter {
                label: subscriptions::window_label(&limit.label).into(),
                used,
                low: 100 - used <= LOW_LEFT,
            }
        })
        .collect()
}

/// When a row's limits reset: "Resets: 5-hour today at 8:40 PM · weekly tomorrow at 1:00 PM". None when none is known.
pub(super) fn resets_line(plan: &PlanUsage, now: i64) -> Option<String> {
    let parts: Vec<String> = row_limits(plan)
        .filter_map(|limit| {
            let at = limit.resets_at.filter(|at| *at > now)?;
            let name = if limit.label == "Session" { "5-hour" } else { "weekly" };
            Some(format!(
                "{name} {}",
                nexus_workbench::limit_stop::resets_on(at, now, &chrono::Local)
            ))
        })
        .collect();
    (!parts.is_empty()).then(|| format!("Resets: {}", parts.join(" · ")))
}

#[cfg(test)]
#[path = "account_chip_tests.rs"]
mod tests;
