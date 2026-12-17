//! A cloud session's Claude accounts: the ones allowed on Cloud in Agents and plans, which its fork page (`session_menu.rs`) and
//! its usage popover (`usage_meter.rs`) offer as they offer this computer's accounts for a session here. A pick puts
//! that account on the session's machine first (`nexus_cloud`'s `use_claude_account`), then asks the machine's
//! workbench for the fork or the switch. The machine reports no usage for an account and moves no session by itself,
//! so a row has no bars and the list no switching setting.

use futures::FutureExt as _;
use futures::future::BoxFuture;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::overlay::OverlaySlot as _;
use super::session_accounts::{Chip, chip_for, side_chip};
use super::{SettingsSection, Workspace};
use crate::cloud::CloudAccount;
use crate::machines::NOT_HERE;
use crate::pages::PageId;
use crate::palette::Palette;
use crate::setup::quiet::link;

/// The account every cloud machine gets at its connect.
const FIRST: &str = "Your Claude plan";
/// An account this computer does not have: another device put it on the machine.
const ELSEWHERE: &str = "Account from another device";

/// An account a cloud session can run on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Choice {
    /// The account's id on the machine; None: the one every machine gets.
    pub id: Option<String>,
    pub label: String,
    pub hint: Option<String>,
}

/// The accounts saved here, the first one's first.
pub(super) fn choices(account: &CloudAccount) -> Vec<Choice> {
    let first = account.claude.connected.then(|| Choice {
        id: None,
        label: FIRST.into(),
        hint: account.claude.hint.clone(),
    });
    let extras = account.claude_accounts.iter().map(|extra| Choice {
        id: Some(extra.id.clone()),
        label: extra.label.clone(),
        hint: Some(extra.hint.clone()),
    });
    first.into_iter().chain(extras).collect()
}

/// [`choices`] on a machine that runs on account `primary` (`""`: the one every machine gets) from its creation: that
/// one is the machine's own, and the one every machine gets goes there only when it is picked.
pub(super) fn choices_on(account: &CloudAccount, primary: &str) -> Vec<Choice> {
    let mut all = choices(account);
    // A removed one: the machine is back on the one every machine gets.
    let Some(at) = all.iter().position(|choice| choice.id.as_deref() == Some(primary)) else {
        return all;
    };
    for choice in all.iter_mut().filter(|choice| choice.id.is_none()) {
        choice.id = Some(nexus_cloud::desktop::MAIN_ACCOUNT.into());
    }
    let mut own = all.remove(at);
    own.id = None;
    all.insert(0, own);
    all
}

/// [`choices`] for a session on machine `machine`.
pub(super) fn choices_for(account: &CloudAccount, machine: &str) -> Vec<Choice> {
    let primary = crate::cloud::get().and_then(|cloud| cloud.machine_account(machine));
    choices_on(account, &primary.unwrap_or_default())
}

/// One account in the popover.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Row {
    pub choice: Choice,
    pub checked: bool,
    pub chip: Option<Chip>,
    /// This computer can put it on the machine.
    pub offered: bool,
}

/// The rows for a session that runs on `running` and is picked for `picked`. An account this computer does not know
/// is listed while the session is on it. None with fewer than two rows: there is nothing to pick.
pub(super) fn rows(choices: Vec<Choice>, running: Option<&str>, picked: Option<&str>) -> Option<Vec<Row>> {
    let known = |id: Option<&str>, all: &[Choice]| all.iter().any(|choice| choice.id.as_deref() == id);
    let mut all = choices.clone();
    for id in [running, picked] {
        if !known(id, &all) {
            all.push(Choice {
                id: id.map(String::from),
                label: if id.is_none() { FIRST } else { ELSEWHERE }.into(),
                hint: None,
            });
        }
    }
    let rows: Vec<Row> = all
        .into_iter()
        .map(|choice| {
            let id = choice.id.as_deref();
            Row {
                checked: id == picked,
                chip: chip_for(id, running, picked),
                // A click on "This turn" takes a waiting pick back: the machine has that account already.
                offered: known(id, &choices) || id == running,
                choice,
            }
        })
        .collect();
    (rows.len() >= 2).then_some(rows)
}

/// Puts account `account` (`""`: the one every machine gets) on machine `machine`.
pub(super) fn send(machine: String, account: String) -> BoxFuture<'static, Result<(), String>> {
    #[cfg(test)]
    if let Some(answer) = tests::sent(&machine, &account) {
        return async move { answer }.boxed();
    }
    let Some(cloud) = crate::cloud::get() else {
        return async { Err(NOT_HERE.to_string()) }.boxed();
    };
    let sent = crate::code_run::runtime().spawn(async move { cloud.use_claude_account(&machine, &account).await });
    async move {
        sent.await
            .unwrap_or_else(|_| Err("The machine's answer was lost.".into()))
    }
    .boxed()
}

/// The fork page's accounts for cloud session `id`; None for a session elsewhere.
pub(super) fn render_fork(
    workspace: &Workspace,
    id: &str,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    let machine = workspace.cloud_machine_id(id)?;
    let line = |text: &str| {
        h_flex()
            .flex_wrap()
            .gap(px(6.))
            .px(px(8.))
            .py(px(6.))
            .text_color(palette.muted)
            .child(text.to_string())
    };
    let account = match &workspace.cloud_ui.account {
        None if crate::cloud::get().is_none() => return Some(line(NOT_HERE).into_any_element()),
        None => return Some(line("Reading your Claude accounts…").into_any_element()),
        Some(Err(error)) => return Some(line(error).into_any_element()),
        Some(Ok(account)) => account,
    };
    let accounts = choices_for(account, &machine);
    let add = |label: &'static str| {
        link("fork-cloud-account-add", label, palette)
            .debug_selector(|| "fork-cloud-account-add".into())
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.overlay.close_session_menu();
                this.open_settings(SettingsSection::Page(PageId::Agents), window, cx);
            }))
    };
    if accounts.len() < 2 {
        let text = "A cloud session forks onto an account that works on Cloud.";
        return Some(line(text).child(add("Add an account")).into_any_element());
    }
    let rows: Vec<AnyElement> = accounts
        .into_iter()
        .enumerate()
        .map(|(ix, choice)| {
            let target = nexus_workbench::ForkSubscription {
                agent: nexus_workbench::event::SessionAgent::Claude,
                account: choice.id.clone(),
            };
            let id = id.to_string();
            account_row(format!("fork-cloud-account-{ix}"), &choice, None, palette)
                .cursor_pointer()
                .hover(|style| super::menu_item_hover(style, palette))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.fork_session(id.clone(), None, Some(target.clone()), window, cx);
                }))
                .into_any_element()
        })
        .collect();
    Some(v_flex().children(rows).into_any_element())
}

/// The popover's account section for a cloud session: "This session runs on", and a row per account.
pub(super) fn render(rows: &[Row], palette: Palette, cx: &mut Context<Workspace>) -> AnyElement {
    let quiet = |text: &'static str| {
        div()
            .px(px(4.))
            .text_size(px(12.))
            .line_height(px(17.))
            .text_color(palette.muted)
            .child(text)
    };
    let list = rows.iter().enumerate().map(|(ix, row)| {
        let side = match row.chip {
            Some(chip) => Some(side_chip(ix, chip, palette)),
            None => row.checked.then(|| {
                Icon::new(gpui_kit::assets::IconName::Check)
                    .size(px(14.))
                    .text_color(palette.foreground)
                    .into_any_element()
            }),
        };
        let element = account_row(format!("usage-cloud-account-{ix}"), &row.choice, side, palette);
        if row.checked || !row.offered {
            return element.into_any_element();
        }
        let account = row.choice.id.clone().unwrap_or_default();
        element
            .cursor_pointer()
            .hover(|style| super::menu_item_hover(style, palette))
            .on_click(cx.listener(move |this, _, _, cx| this.pick_cloud_account(account.clone(), cx)))
            .into_any_element()
    });
    let list: Vec<AnyElement> = list.collect();
    v_flex()
        .gap(px(8.))
        .child(quiet("This session runs on"))
        .child(v_flex().mx(px(-4.)).gap(px(2.)).children(list))
        .child(quiet(
            "A pick starts with the next turn. A cloud session changes account only when you pick one.",
        ))
        .into_any_element()
}

/// One account: its name over its token's hint, and what stands beside it.
fn account_row(id: String, choice: &Choice, side: Option<AnyElement>, palette: Palette) -> Stateful<Div> {
    let selector = id.clone();
    h_flex()
        .id(SharedString::from(id))
        .debug_selector(move || selector.clone())
        .w_full()
        .px(px(8.))
        .py(px(6.))
        .gap(px(8.))
        .rounded(px(8.))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().truncate().text_size(px(13.)).child(choice.label.clone()))
                .children(choice.hint.clone().map(|hint| {
                    div()
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(palette.muted)
                        .child(hint)
                })),
        )
        .children(side)
}

#[cfg(test)]
#[path = "cloud_accounts_tests.rs"]
pub(super) mod tests;
