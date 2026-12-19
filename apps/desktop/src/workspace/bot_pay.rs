//! What a bot page's gauge reads from the window (`pages::bots::pay_strip`): whether the organization lets work run on
//! a person's plan, its name, the person's own budget as the usage popover says it, and this computer's Claude logins
//! as New session's gauge lists them, each with its state on Cloud (`cloud_ready.rs`) and its usage. It also reads one
//! login's limits as the usage popover shows them, reads plans and the cloud setup again, asks for a login's cloud
//! approval (`cloud_start_account::hold`), opens Settings, and opens a run's session (History).
//! Its message box and strip read the window's dictation, model catalog and stash too ([`composer_links`]).
//! The page reads these when it draws, so the workspace does not push them.

use std::rc::Rc;

use gpui_kit::*;

use nexus_workbench::event::SessionAgent;
use nexus_workbench::plans::PlanUsage;

use super::account_chip::account_choices;
use super::cloud_start_account::{Asked, hold};
use super::mic::Field;
use super::overlay::OverlaySlot as _;
use super::usage_meter::{PlanRead, plan_body};
use super::{SettingsSection, Workspace, cloud_ready, mic_actions, new_code, nexus_budget, stash};
use crate::pages::bots::{
    BotLogin, BotMic, BudgetWords, Catalog, ComposerLinks, OnCloud, PayFacts, PayLinks, PlanWords, StashLinks,
};

/// The dictation a bot page's message box in `workspace`'s window shows: the session editor's, writing into the box.
/// The bot page takes the session's place, so the two never show at once.
pub(super) fn composer_links(workspace: WeakEntity<Workspace>) -> ComposerLinks {
    ComposerLinks {
        catalog: catalog(workspace.clone()),
        stash: StashLinks {
            list: Rc::new(stash::bot_drafts),
            take: Rc::new(stash::bot_take),
            drop: Rc::new(stash::bot_drop),
        },
        mic: Rc::new(move |input, cx: &App| {
            let this = workspace.upgrade()?;
            let this = this.read(cx);
            if let Some(reason) = this.account_control_reason() {
                return Some(BotMic::Off(reason));
            }
            let look = this.dictation.look(None, Field::Editor, this.overlay.mic_menu());
            let actions = mic_actions::edit_actions(workspace.clone(), input.clone());
            Some(BotMic::On(look, actions))
        }),
    }
}

/// The session panel's catalog for an agent: the same models, names and levels. The bot's model panel and the New bot
/// dialog's read it.
pub(super) fn catalog(workspace: WeakEntity<Workspace>) -> Catalog {
    Rc::new(move |agent, cx: &App| {
        workspace
            .upgrade()
            .map(|workspace| workspace.read(cx).agent_catalog(agent))
            .unwrap_or_default()
    })
}

/// The links a bot page in `workspace`'s window reads.
pub(super) fn links(workspace: WeakEntity<Workspace>) -> PayLinks {
    let read = workspace.clone();
    let refresh = workspace.clone();
    let set_up = workspace.clone();
    let session = workspace.clone();
    PayLinks {
        facts: Rc::new(move |cx: &App| {
            read.upgrade()
                .map(|workspace| facts(workspace.read(cx), cx))
                .unwrap_or_default()
        }),
        open_page: Rc::new(move |page, window, cx| {
            let _ = workspace.update(cx, |this, cx| {
                this.open_settings(SettingsSection::Page(page), window, cx);
            });
        }),
        limits: Rc::new(|plan| {
            let source = nexus_workbench::allowance::Source::Plan(SessionAgent::Claude);
            plan_body(source, PlanRead::Read(plan), crate::code::now_ms())
        }),
        refresh: Rc::new(move |window, cx| {
            let refreshed = refresh.update(cx, |this, cx| {
                this.probe_plans(cx);
                this.load_cloud_account(window, cx);
            });
            if let Err(error) = refreshed {
                eprintln!("nexus-desktop-gpui: bot gauge: {error}");
            }
        }),
        set_up: Rc::new(move |plan, window, cx| {
            let held = set_up.update(cx, |this, cx| {
                hold(this, plan.account, plan.email, Asked::Bot, window, cx);
            });
            if let Err(error) = held {
                eprintln!("nexus-desktop-gpui: bot gauge: {error}");
            }
        }),
        open_session: Rc::new(move |id, window, cx| {
            let _ = session.update(cx, |this, cx| this.open_cloud_session(&id, window, cx));
        }),
    }
}

fn facts(workspace: &Workspace, cx: &App) -> PayFacts {
    let scope = workspace.org_scope.entity.read(cx);
    let budget = scope
        .spend()
        .and_then(|spend| nexus_budget::card(spend, scope.own_budget()))
        .map(|card| {
            let words = nexus_budget::words(&card, chrono::Utc::now());
            BudgetWords {
                figure: words.figure,
                rest: words.rest,
                used_share: words.used_share,
                caption: words.caption,
            }
        });
    PayFacts {
        plans_allowed: workspace.code_form.access.as_ref().map(|access| access.subscriptions),
        org: workspace.org_label(cx),
        budget,
        logins: logins(workspace, cx),
    }
}

/// This computer's Claude logins, as New session's gauge lists them, each with its state on Cloud and its usage.
/// None until both the plans and the cloud setup are read.
fn logins(workspace: &Workspace, cx: &App) -> Option<Vec<BotLogin>> {
    // A bot runs on Cloud with this computer's logins, never a server's.
    let plans = workspace.plan_probe.local_reading()?.as_ref().ok()?;
    let setup = workspace.cloud_ui.account.as_ref()?.as_ref().ok()?;
    let held = cloud_ready::held(workspace, cx);
    let held = held.as_ref().map(|(account, failed)| (account.as_deref(), *failed));
    let failed = cloud_ready::failed(workspace, cx);
    let now = crate::code::now_ms();
    let logins = account_choices(plans, SessionAgent::Claude)
        .into_iter()
        .map(|plan| BotLogin {
            plan: plan.clone(),
            cloud: match cloud_ready::cloud_id(setup, plan.account.as_deref()) {
                Some(id) => OnCloud::Ready(id),
                None if cloud_ready::on_cloud(setup, plan, held) == cloud_ready::OnCloud::SettingUp => {
                    OnCloud::SettingUp
                }
                // A failed approval says why in the row, which offers Set up again.
                None => match &failed {
                    Some((account, why)) if *account == plan.account => OnCloud::Failed(why.clone()),
                    _ => OnCloud::NotSetUp,
                },
            },
            gauge: plan_words(plan, now),
        })
        .collect();
    Some(logins)
}

/// A login's usage, as the session's gauge reads it (`new_code::usage_parts`). None when it failed to read: the bot's
/// ring then stays empty.
fn plan_words(plan: &PlanUsage, now: i64) -> Option<PlanWords> {
    use nexus_workbench::allowance::{self, LOW_ALLOWANCE};
    if plan.error.is_some() {
        return None;
    }
    let shown = new_code::five_hour(Some(plan), None, now)?;
    let low = allowance::limiting_for(Some(plan), None, now).is_some_and(|tightest| tightest.left <= LOW_ALLOWANCE);
    Some(PlanWords {
        percent: shown.used(),
        low,
    })
}
