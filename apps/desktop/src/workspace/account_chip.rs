//! The plan chip at the end of the New session strip (the usage donut with the account), and its menu: which of the
//! agent's plan accounts new sessions start on, what each has left, and whether sessions move to another account near
//! a limit.
//! A pick saves the agent's account, as the Settings radio does; running sessions keep theirs. The chip shows for any
//! agent with two or more signed-in accounts, so an agent that gains accounts gets it with no change here.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::event::{SessionAgent, Via};
use nexus_workbench::plans::{Limit, PlanUsage};

use super::code_dock::{menu_label, menu_row};
use super::new_code::{DROP, LaunchMenu, UsageParts, menu_under_box};
use super::overlay::OverlaySlot as _;
use super::{MenuTrigger, Workspace, menu_item_hover};
use crate::motion::{self, TweenExt as _};
use crate::pages::subscriptions::{self, LOW_LEFT};
use crate::palette::Palette;

/// Wide enough for a long work email beside its plan, and two meters under it.
const MENU_WIDTH: f32 = 320.;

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

/// What is left (0 to 100) of the account's busiest limit, when one is known.
pub(super) fn left(plan: &PlanUsage) -> Option<i64> {
    plan.limits
        .iter()
        .map(|limit| 100 - subscriptions::used_pct(limit))
        .min()
}

/// The two limits a row shows: the session's and the week's.
fn row_limits(plan: &PlanUsage) -> impl Iterator<Item = &Limit> {
    ["Session", "Weekly"]
        .into_iter()
        .filter_map(|label| plan.limits.iter().find(|limit| limit.label == label))
}

impl Workspace {
    /// The chip's accounts: the session pays with the person's plan on this computer, and the agent has two or more.
    fn chip_accounts(&self) -> Vec<&PlanUsage> {
        let agent = self.code_form.agent;
        let here = self.harness_machine().is_none() && !self.cloud_ui.on;
        let has_accounts = nexus_workbench::harness::harness(agent).accounts().is_some();
        if !here || !has_accounts || self.code_form.effective_via() != Via::Subscription {
            return vec![];
        }
        let Some(plans) = self.plan_probe.plans() else {
            return vec![];
        };
        let choices = account_choices(plans, agent);
        if choices.len() > 1 { choices } else { vec![] }
    }

    /// Whether the New session composer shows the account chip (the agent has two or more plan accounts here).
    pub(super) fn has_account_chip(&self) -> bool {
        !self.chip_accounts().is_empty()
    }

    /// Next account's key: new sessions start on the account after the active one, saved as a pick in the menu.
    pub(super) fn next_account(&mut self, cx: &mut Context<Self>) {
        if let Some(account) = next_account(&self.chip_accounts()) {
            self.pick_account(account, cx);
        }
    }

    /// The plan chip at the end of the New session strip, "[ring] 36% ⌄": the usage donut and its number. Its tooltip
    /// names the account new sessions start on. It opens the accounts' menu; Usage details there opens the usage
    /// popover. A narrow box drops the chevron (`composer_strip::StripTier`). None while the agent has one account
    /// here: the plain usage donut stands in.
    pub(super) fn render_plan_chip(
        &self,
        usage: Option<UsageParts>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let accounts = self.chip_accounts();
        let current = accounts.iter().find(|plan| plan.active).or(accounts.first())?;
        let tier = self.composer.state(cx).layout.strip;
        let open = self.overlay.launch_menu() == Some(LaunchMenu::Account);
        let login = subscriptions::login_name(current);
        let low = left(current).filter(|left| *left <= LOW_LEFT);
        let vendor = subscriptions::vendor(self.code_form.agent);
        let whose = format!("New sessions start on {login}'s {vendor} plan");
        let (mark, text, tip) = match usage {
            Some(UsageParts { mark, text, hint }) => (mark, text, format!("{whose}. {hint}")),
            // No usage to read: the account's dot says whether it runs low.
            None => (
                div()
                    .flex_none()
                    .size(px(6.))
                    .rounded_full()
                    .bg(if low.is_some() { palette.warning } else { palette.live })
                    .into_any_element(),
                low.map(|left| format!("{}% used", 100 - left)),
                whose,
            ),
        };
        let tip = SharedString::from(tip);
        let chip = h_flex()
            .id("launch-account")
            .debug_selector(|| "launch-account".into())
            .role(Role::Button)
            .flex_none()
            .h(px(26.))
            .px(px(4.))
            .gap(px(5.))
            .rounded(px(6.))
            .text_size(px(13.))
            .text_color(palette.faint)
            .cursor_pointer()
            .hover(|style| style.text_color(palette.foreground))
            .when(open, |chip| chip.bg(palette.menu_hover).text_color(palette.foreground))
            .aria_label(tip.clone())
            .when(!open, |chip| {
                chip.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            })
            .menu_trigger(
                open,
                cx,
                |this| this.overlay.launch_menu() == Some(LaunchMenu::Account),
                |this, window, cx| this.toggle_launch_menu(LaunchMenu::Account, window, cx),
            )
            .child(mark)
            .children(text)
            .when(tier.plan_chevron, |chip| {
                chip.child(
                    Icon::new(Lucide::ChevronDown)
                        .size(px(14.))
                        .text_color(palette.faint)
                        .with_tween(
                            "launch-account-chevron",
                            if open { 1. } else { 0. },
                            motion::Tween::new(motion::COLLAPSE, motion::ease_out),
                            |icon, turn| icon.rotate(radians(std::f32::consts::PI * turn)),
                        ),
                )
            });
        // The menu opens as the model panel does: it drops from the chip on `MENU_IN`, and leaves faster on `MENU_OUT`.
        let menu = motion::presence("launch-account-menu", open, cx).map(|phase| {
            let menu = self.render_account_menu(&accounts, palette, cx);
            menu_under_box(phase.menu("launch-account-menu", DROP, menu), true)
        });
        Some(
            div()
                .relative()
                .flex_none()
                .child(chip)
                .children(menu)
                .children(self.render_usage_meter(palette, cx))
                .into_any_element(),
        )
    }

    fn render_account_menu(&self, accounts: &[&PlanUsage], palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let agent = self.code_form.agent;
        let rows: Vec<_> = accounts
            .iter()
            .enumerate()
            .map(|(ix, plan)| {
                let account = plan.account.clone();
                account_row(ix, plan, palette)
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_account(account.clone(), cx)))
            })
            .collect();
        let rule = || div().h(px(1.)).mx(px(8.)).my(px(4.)).bg(palette.border.opacity(0.7));
        self.launch_box("launch-account-menu", MENU_WIDTH, palette, cx)
            .child(menu_label("New sessions start on", palette))
            .children(rows)
            .child(rule())
            .child(switching_row(
                "launch-account-switching",
                agent,
                "Near a limit, a session moves to the account with the most left".into(),
                palette,
                cx,
            ))
            .child(rule())
            // The plan chip stands in for the usage donut, so its menu reaches the usage popover.
            .when(self.composer_plan().is_some(), |menu| {
                menu.child(
                    menu_row("launch-account-usage", "Usage details".into(), None, false, palette).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.overlay.close_launch_menu();
                            this.toggle_usage_meter(cx);
                        }),
                    ),
                )
            })
            .child(
                menu_row(
                    "launch-account-manage",
                    "Add or manage accounts…".into(),
                    None,
                    false,
                    palette,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.overlay.close_launch_menu();
                    this.open_settings(super::SettingsSection::Page(crate::pages::PageId::Agents), window, cx);
                })),
            )
            .into_any_element()
    }

    /// New sessions of the form's agent start on `account`. The check moves at once; the save follows, and a failed
    /// save reads the accounts again, so the menu never shows a pick that did not stick.
    pub(super) fn pick_account(&mut self, account: Option<String>, cx: &mut Context<Self>) {
        let agent = self.code_form.agent;
        self.overlay.close_launch_menu();
        if let Some(plans) = self.plan_probe.plans_mut() {
            for plan in plans.iter_mut().filter(|plan| plan.agent == agent) {
                plan.active = plan.account == account;
            }
        }
        let saving = subscriptions::pick(agent, account);
        cx.spawn(async move |this, cx| {
            let saved = saving.await;
            let applied = this.update(cx, |this, cx| {
                match saved {
                    Ok(settings) => {
                        this.settings_saved(&settings);
                        this.recheck_readiness(cx);
                    }
                    Err(error) => {
                        this.composer.edit(cx, |composer, _| composer.note = Some(error.into()));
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
        let saving = subscriptions::set_switching(agent, on);
        cx.spawn(async move |this, cx| {
            let saved = saving.await;
            let applied = this.update(cx, |this, cx| {
                match saved {
                    Ok(settings) => this.settings_saved(&settings),
                    Err(error) => {
                        subscriptions::note_switching(agent, !on);
                        this.composer.edit(cx, |composer, _| composer.note = Some(error.into()));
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

/// One account: its name and plan, checked when new sessions start on it, and what its session and week have left.
fn account_row(ix: usize, plan: &PlanUsage, palette: Palette) -> Stateful<Div> {
    let meters: Vec<_> = row_limits(plan).map(|limit| meter(limit, palette)).collect();
    v_flex()
        .id(SharedString::from(format!("launch-account-{ix}")))
        .w_full()
        .px(px(10.))
        .py(px(6.))
        .gap(px(6.))
        .rounded(px(8.))
        .cursor_pointer()
        .hover(|style| menu_item_hover(style, palette))
        .child(
            h_flex()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.5))
                        .child(subscriptions::login_name(plan)),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(palette.faint)
                        .child(subscriptions::plan_name(plan)),
                )
                .child(div().flex_none().size(px(14.)).when(plan.active, |slot| {
                    slot.child(Icon::new(Lucide::Check).size(px(14.)).text_color(palette.foreground))
                })),
        )
        .when(!meters.is_empty(), |row| {
            row.child(h_flex().gap(px(12.)).children(meters))
        })
}

/// A limit in a row: "This week  92% used" over a thin bar of what is used, amber when little is left.
fn meter(limit: &Limit, palette: Palette) -> Div {
    let used = subscriptions::used_pct(limit);
    let left = 100 - used;
    let color = if left <= LOW_LEFT {
        palette.warning
    } else {
        palette.muted
    };
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(4.))
        .child(
            h_flex()
                .justify_between()
                .gap(px(6.))
                .text_size(px(11.5))
                .text_color(palette.faint)
                .child(subscriptions::window_label(&limit.label))
                .child(div().text_color(color).child(format!("{used}% used"))),
        )
        .child(
            div().h(px(3.)).w_full().rounded(px(1.5)).bg(palette.menu_hover).child(
                div()
                    .h_full()
                    .rounded(px(1.5))
                    .w(relative(used as f32 / 100.))
                    .bg(color),
            ),
        )
}

#[cfg(test)]
#[path = "account_chip_tests.rs"]
mod tests;
