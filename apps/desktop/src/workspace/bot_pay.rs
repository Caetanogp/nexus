//! What a bot page's who-pays strip reads from the window (`pages::bots::pay_strip`): whether the organization lets
//! work run on a person's plan, the person's own budget as the usage popover says it, this computer's Claude plan
//! usage as the session's gauge shows it, a way to open Settings, and a way to open a run's session (History).
//! Its message box and strip read the window's dictation, model catalog and stash too ([`composer_links`]).
//! The page reads these when it draws, so the workspace does not push them.

use std::rc::Rc;

use gpui_kit::*;

use nexus_workbench::event::SessionAgent;

use super::mic::Field;
use super::overlay::OverlaySlot as _;
use super::usage_meter::PlanRead;
use super::{SettingsSection, Workspace, mic_actions, new_code, nexus_budget, stash};
use crate::pages::bots::{BotMic, BudgetWords, Catalog, ComposerLinks, PayFacts, PayLinks, PlanWords, StashLinks};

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
        budget,
        plan: plan(workspace),
    }
}

/// This computer's Claude plan usage, as the session's gauge reads it for a new session (`new_code::usage_parts`).
/// None while unread, failed or signed out here: the bot's ring then stays empty.
fn plan(workspace: &Workspace) -> Option<PlanWords> {
    use nexus_workbench::allowance::{self, LOW_ALLOWANCE, Login, Source};
    let agent = SessionAgent::Claude;
    let plans = workspace.plan_probe.reading()?.as_ref().ok()?;
    let plan = allowance::plan_for(plans, agent, Login::NewSession, None)?;
    if plan.error.is_some() {
        return None;
    }
    let now = crate::code::now_ms();
    let shown = new_code::five_hour(Some(plan), None, now)?;
    let low = allowance::limiting_for(Some(plan), None, now).is_some_and(|tightest| tightest.left <= LOW_ALLOWANCE);
    Some(PlanWords {
        percent: shown.used(),
        low,
        detail: new_code::usage_hint(Source::Plan(agent), PlanRead::Read(Some(plan)), now),
    })
}
