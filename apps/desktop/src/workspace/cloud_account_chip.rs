//! The account chip of a new cloud session, "Claude · ana@acme.dev", beside the Cloud chip, and its menu. A cloud
//! session starts on the Active account. The menu lists the other accounts that work on Cloud, and a pick holds for
//! the next start only: it changes no setting. The chip shows with two or more accounts to pick from, as this
//! computer's plan chip does (`account_chip.rs`).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_new_session::chips::context_chip;
use nexus_desktop_new_session::where_line::menu_chip;
use nexus_workbench::allowance::Login;
use nexus_workbench::event::{SessionAgent, Via};
use nexus_workbench::plans::PlanUsage;

use super::account_chip::account_choices;
use super::code_dock::menu_label;
use super::new_code::LaunchMenu;
use super::overlay::OverlaySlot as _;
use super::{Workspace, menu_item_hover};
use crate::cloud::CloudAccount;
use crate::i18n::tr;
use crate::pages::subscriptions;
use crate::palette::Palette;

const MENU_WIDTH: f32 = 300.;

/// An account a new cloud session can start on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Choice {
    /// The plan account's id here (`a_…`); `""` is the agent's own login.
    pub id: String,
    pub name: String,
    pub active: bool,
    /// It has a cloud approval. The Active account is listed without one: the start asks for it.
    pub ready: bool,
}

/// Whether plan account `local` (None: the agent's own login) works on Cloud.
fn works_on_cloud(account: &CloudAccount, local: Option<&str>) -> bool {
    match local {
        None => account.claude.connected,
        Some(local) => account
            .claude_accounts
            .iter()
            .any(|extra| extra.local.as_deref() == Some(local)),
    }
}

/// The Active account, then the others that work on Cloud.
pub(super) fn choices(plans: &[PlanUsage], account: &CloudAccount) -> Vec<Choice> {
    let logins = account_choices(plans, SessionAgent::Claude);
    let active = logins
        .iter()
        .position(|plan| plan.active)
        .or_else(|| logins.iter().position(|plan| plan.account.is_none()));
    let mut choices: Vec<Choice> = logins
        .iter()
        .enumerate()
        .map(|(ix, plan)| Choice {
            id: plan.account.clone().unwrap_or_default(),
            name: subscriptions::login_name(plan),
            active: Some(ix) == active,
            ready: works_on_cloud(account, plan.account.as_deref()),
        })
        .filter(|choice| choice.active || choice.ready)
        .collect();
    choices.sort_by_key(|choice| !choice.active);
    choices
}

/// The choice the session starts on: the pick while it is still offered, else the Active account.
pub(super) fn chosen<'a>(choices: &'a [Choice], pick: Option<&str>) -> Option<&'a Choice> {
    pick.and_then(|pick| choices.iter().find(|choice| choice.id == pick))
        .or_else(|| choices.iter().find(|choice| choice.active))
}

/// What the chip offers for the new session now. Empty when there is nothing to pick.
fn offered(workspace: &Workspace) -> Vec<Choice> {
    let form = &workspace.code_form;
    let claude_plan =
        form.agent == SessionAgent::Claude && form.provider.is_none() && form.effective_via() == Via::Subscription;
    if !workspace.cloud_ui.on || !claude_plan {
        return Vec::new();
    }
    let (Some(plans), Some(Ok(account))) = (workspace.plan_probe.plans(), &workspace.cloud_ui.account) else {
        return Vec::new();
    };
    let choices = choices(plans, account);
    if choices.len() > 1 { choices } else { Vec::new() }
}

/// The account the person picked for the next cloud start: a plan account's id, `""` the agent's own login. None:
/// the Active account.
pub(super) fn picked(workspace: &Workspace) -> Option<String> {
    let choices = offered(workspace);
    let choice = chosen(&choices, workspace.cloud_ui.account_pick.as_deref())?;
    (!choice.active).then(|| choice.id.clone())
}

/// The login of [`picked`]'s account, as plans are read: None is the Active account.
pub(super) fn login(pick: Option<&str>) -> Login<'_> {
    match pick {
        None => Login::NewSession,
        Some("") => Login::Of(None),
        Some(account) => Login::Of(Some(account)),
    }
}

fn pick(workspace: &mut Workspace, choice: &Choice, cx: &mut Context<Workspace>) {
    workspace.cloud_ui.account_pick = (!choice.active).then(|| choice.id.clone());
    workspace.overlay.close_launch_menu();
    cx.notify();
}

/// The chip, or None when there is nothing to pick.
pub(super) fn render(
    workspace: &Workspace,
    plain: bool,
    frosted: bool,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    let choices = offered(workspace);
    let choice = chosen(&choices, workspace.cloud_ui.account_pick.as_deref())?;
    let open = workspace.overlay.launch_menu() == Some(LaunchMenu::Account);
    let label = SharedString::from(format!("Claude · {}", choice.name));
    let chip = context_chip(
        "launch-cloud-account",
        Lucide::User,
        label,
        Some(open),
        frosted,
        palette,
    );
    Some(
        menu_chip(
            workspace,
            chip,
            LaunchMenu::Account,
            "launch-cloud-account-menu",
            plain,
            palette,
            cx,
        )
        .into_any_element(),
    )
}

/// The chip's menu.
pub(super) fn menu(workspace: &Workspace, palette: Palette, cx: &mut Context<Workspace>) -> AnyElement {
    let choices = offered(workspace);
    let on = chosen(&choices, workspace.cloud_ui.account_pick.as_deref()).cloned();
    let rows: Vec<AnyElement> = choices
        .into_iter()
        .enumerate()
        .map(|(ix, choice)| {
            let checked = on.as_ref() == Some(&choice);
            let selector = format!("launch-cloud-account-{ix}");
            let state = match (choice.active, choice.ready) {
                (true, true) => tr("Active · works on Cloud"),
                (true, false) => tr("Active · Claude asks you to approve Cloud when you send"),
                (false, _) => tr("Works on Cloud"),
            };
            h_flex()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector.clone())
                .role(Role::MenuItem)
                .w_full()
                .px(px(10.))
                .py(px(6.))
                .gap(px(8.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(|style| menu_item_hover(style, palette))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().text_size(px(13.5)).child(choice.name.clone()))
                        .child(div().text_size(px(12.)).text_color(palette.muted).child(state)),
                )
                .child(div().flex_none().size(px(14.)).when(checked, |slot| {
                    slot.child(Icon::new(Lucide::Check).size(px(14.)).text_color(palette.foreground))
                }))
                .on_click(cx.listener(move |this, _, _, cx| pick(this, &choice, cx)))
                .into_any_element()
        })
        .collect();
    workspace
        .launch_box("launch-cloud-account-menu", MENU_WIDTH, palette, cx)
        .child(menu_label("Claude account", palette))
        .children(rows)
        .into_any_element()
}

#[cfg(test)]
#[path = "cloud_account_chip_tests.rs"]
pub(super) mod tests;
