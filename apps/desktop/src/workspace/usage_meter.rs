//! The usage popover over the composer's usage gauge (`render_usage_donut` in `new_code.rs`). A click on the gauge
//! opens it in place, instead of opening Settings. It shows each limit of the session's plan (the 5-hour, the weekly
//! and each model's week): how much is used, a bar and when it resets. Under the plan, a person signed in to Nexus
//! sees their own Nexus budget (`nexus_budget.rs`). A Nexus-paid session shows only that budget ([`parts`]). Then the
//! session's cost and context, when one is open.
//!
//! It opens and closes with the design system's menu motion (`motion::presence` and `Phase::menu`): it fades in as it
//! rises from the gauge over `MENU_IN`, and fades back toward it over `MENU_OUT`.

use crate::workspace::overlay::{Overlay, OverlaySlot};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::allowance::{self, Allowance, LOW_ALLOWANCE, Source};
use nexus_workbench::event::{SessionAgent, SessionConnection, Via};
use nexus_workbench::harness::harness;
use nexus_workbench::plans::{Limit, PlanUsage};

use super::code_dock::menu_box;
use super::code_title::code_meter::share;
use super::{View, Workspace};
use super::{cloud_accounts, nexus_budget, session_accounts};
use crate::palette::Palette;
use crate::ui::format::{compact_caps, usd_rounded_cents};

/// The popover's width: a limit's reset line fits on one row.
const WIDTH: f32 = 300.;
/// With the session's accounts: a work email beside its chip, and two bars with their reset times under it.
const ACCOUNTS_WIDTH: f32 = 320.;

/// How far the popover travels as it opens: up, rising from a gauge under it; down, dropping from one over it.
const RISE: f32 = 4.;

/// What the composer knows of the session's plan. A read with no plan means no signed-in plan for its account.
#[derive(Clone, Copy)]
pub(super) enum PlanRead<'a> {
    Checking,
    Failed(&'a str),
    /// The plan pays for the session, but its harness has no reader for its limits.
    NotReported(SessionAgent),
    Read(Option<&'a PlanUsage>),
}

impl PlanRead<'_> {
    pub(super) fn not_reported(source: Source) -> Option<Self> {
        match source {
            Source::Plan(agent) if !harness(agent).reads_plan_usage() => Some(Self::NotReported(agent)),
            _ => None,
        }
    }
}

/// Resolve who pays before checking whether a provider plan has a reader.
pub(super) fn composer_plan_source(
    agent: SessionAgent,
    via: Via,
    connection: Option<&SessionConnection>,
) -> Option<(Source, Option<PlanRead<'static>>)> {
    let source = allowance::source(agent, via, connection)?;
    Some((source, PlanRead::not_reported(source)))
}

/// The parts the popover shows, from the top.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Parts {
    /// The provider plan's limits only: nobody is signed in to Nexus.
    Plan,
    /// The provider plan's limits, then the person's Nexus budget.
    PlanThenNexus,
    /// The person's Nexus budget only: Nexus pays for the session.
    Nexus,
}

/// What the popover shows for a session `source` pays for. A Nexus-paid session shows its budget once, not twice.
pub(super) fn parts(source: Source, signed_in: bool) -> Parts {
    match source {
        Source::Nexus => Parts::Nexus,
        Source::Plan(_) if signed_in => Parts::PlanThenNexus,
        Source::Plan(_) => Parts::Plan,
    }
}

impl Parts {
    /// "Provider plan allowances are separate." shows only when the plan is not in view to say so itself.
    fn separate_note(self) -> bool {
        self == Parts::Nexus
    }
}

/// Says Nexus cannot read the agent's plan usage, and where to check it.
pub(super) fn unreported_plan_note(agent: SessionAgent) -> String {
    let ui = crate::agents::ui(agent);
    let mut text = format!("Nexus can't read {}'s plan usage.", ui.short_name());
    if let Some(help) = ui.plan_usage_help() {
        text.push(' ');
        text.push_str(help);
    }
    text
}

/// What to show when the selected subscription has no signed-in account.
pub(super) fn no_signed_in_note(source: Source) -> String {
    if let Source::Plan(agent) = source
        && let Some(note) = crate::agents::ui(agent).plan_sign_in_note()
    {
        return note.into();
    }
    format!("No signed-in {} plan for this session's account.", source.name())
}

impl Workspace {
    /// The open session's plan accounts (`session_accounts.rs`), when two or more on this computer pay for it. None
    /// for a session on another machine, on a saved provider or on an API key.
    pub(super) fn session_accounts(&self) -> Option<session_accounts::Accounts<'_>> {
        let session = self.code_session()?;
        if session.machine.is_some() || session.saved_provider || session.via != Via::Subscription {
            return None;
        }
        let folders = harness(session.agent).accounts()?;
        let picked = session.account.as_deref();
        // The live agent's account; the saved one when no agent runs. They differ while a pick waits.
        let running = session
            .connection
            .as_ref()
            .map_or(picked, |connection| connection.selected_account.as_deref());
        session_accounts::accounts(
            self.plan_probe.plans()?,
            session.agent,
            running,
            picked,
            folders.moves_running_session,
        )
    }

    /// The account the open session moves to at its next turn, while a pick waits: its name.
    pub(super) fn waiting_account(&self) -> Option<String> {
        if let Some(rows) = self.cloud_session_accounts() {
            let next = |row: &cloud_accounts::Row| row.chip == Some(session_accounts::Chip::NextTurn);
            return rows.into_iter().find(next).map(|row| row.choice.label);
        }
        self.session_accounts()?.waiting()
    }

    /// The open session runs on `account` (`""`: the agent's own login) from its next turn (`wb_thread_update`). The
    /// rows follow the session's summary when the workbench answers; a refusal shows as the composer's note.
    pub(super) fn pick_session_account(&mut self, account: String, cx: &mut Context<Self>) {
        let Some(id) = self.code_session().map(|session| session.id.clone()) else {
            return;
        };
        self.set_session_account(id, account, cx);
    }

    /// Session `id` runs on `account` from its next turn.
    pub(super) fn set_session_account(&mut self, id: String, account: String, cx: &mut Context<Self>) {
        if let Some(runs) = self.runs(&id) {
            runs.update_session(nexus_workbench::api::UpdateArgs {
                thread_id: id,
                account: Some(account),
                ..Default::default()
            });
        }
        cx.notify();
    }

    /// The open cloud session's accounts, when it runs on a plan and has two or more to pick from.
    pub(super) fn cloud_session_accounts(&self) -> Option<Vec<cloud_accounts::Row>> {
        let session = self.code_session()?;
        let machine = session.machine.as_deref()?;
        if !self.machine_source.is_cloud(machine)
            || session.saved_provider
            || session.via != Via::Subscription
            || nexus_workbench::cloud_agent::plan_sign_in_env(session.agent).is_none()
        {
            return None;
        }
        let account = self.cloud_ui.account.as_ref()?.as_ref().ok()?;
        let picked = session.account.as_deref();
        let running = session
            .connection
            .as_ref()
            .map_or(picked, |connection| connection.selected_account.as_deref());
        cloud_accounts::rows(cloud_accounts::choices_for(account, machine), running, picked)
    }

    /// The open cloud session runs on `account` from its next turn, once its machine has it. A refusal shows as the
    /// composer's note.
    pub(super) fn pick_cloud_account(&mut self, account: String, cx: &mut Context<Self>) {
        let Some(id) = self.code_session().map(|session| session.id.clone()) else {
            return;
        };
        let Some(machine) = self.cloud_machine_id(&id) else {
            return;
        };
        let sent = cloud_accounts::send(machine, account.clone());
        cx.spawn(async move |this, cx| {
            let sent = sent.await;
            let _ = this.update(cx, |this, cx| {
                match sent {
                    Ok(()) => this.set_session_account(id, account, cx),
                    Err(error) => {
                        let note = format!("The session keeps its account. {error}");
                        this.composer.edit(cx, |composer, _| composer.note = Some(note.into()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn toggle_usage_meter(&mut self, cx: &mut Context<Self>) {
        self.toggle_overlay(Overlay::UsageMeter);
        if self.overlay.usage_meter() {
            // A read older than a minute is read again; the popover shows the new figures when they come.
            self.probe_plans(cx);
            if let Some(id) = self.code_session().map(|session| session.id.clone()) {
                self.read_cloud_accounts(&id, cx);
            }
        }
        cx.notify();
    }

    /// The popover, while open or leaving; anchored to the gauge's frame, which must be `relative`.
    pub(super) fn render_usage_meter(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let phase = crate::motion::presence("usage-meter", self.overlay.usage_meter(), cx)?;
        let (source, read, _) = self.composer_plan()?;
        let now = crate::code::now_ms();
        // An open session whose plan has two or more accounts here lists them, each with its limits, and takes a pick
        // (`session_accounts.rs`). Otherwise the one plan shows, as before.
        let accounts = matches!(source, Source::Plan(_))
            .then(|| self.session_accounts())
            .flatten();
        let cloud = matches!(source, Source::Plan(_))
            .then(|| self.cloud_session_accounts())
            .flatten();
        let width = if accounts.is_some() || cloud.is_some() {
            ACCOUNTS_WIDTH
        } else {
            WIDTH
        };
        let mut card = menu_box("usage-meter", width, palette)
            .p(px(12.))
            .gap(px(12.))
            .text_size(px(13.))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                if this.overlay.usage_meter() {
                    this.overlay.close_usage_meter();
                    cx.notify();
                }
            }));
        let parts = parts(source, self.account_gateway().is_some());
        card = match parts {
            Parts::Nexus => card.child(self.nexus_budget(parts, palette, cx)),
            Parts::Plan | Parts::PlanThenNexus => match &accounts {
                Some(accounts) => card.child(session_accounts::render(accounts, now, palette, cx)),
                None => card.child(plan_body(source, read, now, palette)),
            },
        };
        card = card.children(cloud.as_ref().map(|rows| cloud_accounts::render(rows, palette, cx)));
        // Under the plan, the budget waits for its figures: the plan's part shows on its own until they come.
        let budget_read = self.org_scope.entity.read(cx).spend().is_some();
        if parts == Parts::PlanThenNexus && budget_read {
            card = card.child(
                div()
                    .pt(px(12.))
                    .border_t_1()
                    .border_color(palette.border)
                    .child(self.nexus_budget(parts, palette, cx)),
            );
        }
        card = card.children(self.session_facts(source, palette));
        let page = if source == Source::Nexus {
            (crate::pages::PageId::Usage, "Usage in Settings")
        } else {
            (crate::pages::PageId::Subscriptions, "Plans in Settings")
        };
        let link = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .text_size(px(12.))
                .text_color(palette.muted)
                .cursor_pointer()
                .hover(|style| style.text_color(palette.foreground))
                .child(text)
        };
        let accounts_page = match (&accounts, &cloud) {
            (Some(_), _) | (_, Some(_)) => Some(crate::pages::PageId::Agents),
            (None, None) => None,
        };
        let manage = accounts_page.map(|page| {
            link("usage-meter-accounts", "Add or manage accounts…").on_click(cx.listener(move |this, _, window, cx| {
                this.overlay.close_usage_meter();
                this.open_settings(super::SettingsSection::Page(page), window, cx);
            }))
        });
        card = card.child(
            h_flex()
                .justify_end()
                .when(manage.is_some(), |row| row.justify_between())
                .children(manage)
                .child(
                    link("usage-meter-settings", page.1).on_click(cx.listener(move |this, _, window, cx| {
                        this.overlay.close_usage_meter();
                        this.open_native(page.0, window, cx);
                    })),
                ),
        );
        // Under Home's large composer it drops from the gauge; over a session's it rises from it (as `stash.rs`).
        let below = matches!(self.view, View::NewCode);
        let (anchor, offset, travel) = if below {
            (Anchor::TopRight, point(px(0.), px(34.)), -RISE)
        } else {
            (Anchor::BottomRight, point(px(0.), px(-8.)), RISE)
        };
        let card = phase.menu("usage-meter", travel, card);
        Some(
            div()
                .absolute()
                .top_0()
                .right_0()
                .child(
                    deferred(
                        anchored()
                            .anchor(anchor)
                            .offset(offset)
                            .snap_to_window_with_margin(px(12.))
                            .child(card),
                    )
                    .with_priority(1),
                )
                .into_any_element(),
        )
    }

    /// The person's own Nexus budget, never the organization's.
    fn nexus_budget(&self, parts: Parts, palette: Palette, cx: &App) -> AnyElement {
        let head = header("Nexus Gateway", None, None, palette);
        let scope = self.org_scope.entity.read(cx);
        let card = scope
            .spend()
            .and_then(|spend| nexus_budget::card(spend, scope.own_budget()));
        let Some(card) = card else {
            return v_flex()
                .gap(px(8.))
                .child(head)
                .child(quiet("Reading your budget…", palette))
                .into_any_element();
        };
        let words = nexus_budget::words(&card, chrono::Utc::now());
        v_flex()
            .gap(px(8.))
            .child(head)
            .child(
                h_flex()
                    .gap(px(4.))
                    .text_size(px(12.))
                    .text_color(palette.muted)
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(palette.foreground)
                            .child(words.figure),
                    )
                    .child(words.rest),
            )
            .children(words.used_share.map(|used| bar(used, false, palette)))
            .child(quiet(words.caption, palette))
            .when(parts.separate_note(), |body| {
                body.child(quiet("Provider plan allowances are separate.", palette))
            })
            .into_any_element()
    }

    /// The open session's cost and how full its context is.
    fn session_facts(&self, source: Source, palette: Palette) -> Option<AnyElement> {
        let session = self.code_session()?;
        // On the person's plan the bars above are the usage: the agent's dollar estimate is left out.
        let cost = (!session.plan_billed()).then(|| {
            if source == Source::Nexus {
                usd_rounded_cents(session.cost_usd)
            } else {
                format!("{} est.", usd_rounded_cents(session.cost_usd))
            }
        });
        let context = match (session.context, share(session.context)) {
            (Some((tokens, size)), Some((_, percent))) => Some(format!(
                "{} of {} ({percent}%)",
                compact_caps(tokens),
                compact_caps(size)
            )),
            _ => None,
        };
        Some(
            v_flex()
                .gap(px(6.))
                .pt(px(12.))
                .border_t_1()
                .border_color(palette.border)
                .text_size(px(12.))
                .children(cost.map(|cost| fact("This session", cost, palette)))
                .children(context.map(|context| fact("Context", context, palette)))
                .into_any_element(),
        )
    }
}

/// A provider plan: its name and account, then each limit; or why it cannot be read.
fn plan_body(source: Source, read: PlanRead<'_>, now: i64, palette: Palette) -> AnyElement {
    let name = source.name();
    let title = format!("{name} plan");
    let plan = match read {
        PlanRead::Checking => return note(title, format!("Checking your {name} plan usage…"), palette),
        PlanRead::Failed(error) => {
            return note(
                title,
                format!("Could not read your {name} plan usage: {error}"),
                palette,
            );
        }
        PlanRead::NotReported(agent) => return note(title, unreported_plan_note(agent), palette),
        PlanRead::Read(None) => return note(title, no_signed_in_note(source), palette),
        PlanRead::Read(Some(plan)) => plan,
    };
    // A Google Cloud sign-in is no Google AI plan: its badge names the project.
    let title = if plan.google_cloud {
        "Antigravity".to_string()
    } else {
        title
    };
    let head = header(&title, plan.email.as_deref(), plan.plan.as_deref(), palette);
    if let Some(error) = &plan.error {
        return note_with(head, format!("Could not read your {name} plan usage: {error}"), palette);
    }
    let usage = crate::agents::ui(plan.agent).plan_usage_details(plan, now);
    if let Some(ref detail) = usage
        && !detail.has_limit
    {
        return note_with(head, detail.note.clone(), palette);
    }
    let rows: Vec<AnyElement> = plan
        .limits
        .iter()
        .filter_map(|limit| limit_row(limit, name, now, palette))
        .collect();
    if rows.is_empty() {
        let note = if plan.google_cloud {
            nexus_workbench::plans::CLOUD_USAGE_NOTE.to_string()
        } else {
            format!("Your {name} plan reported no usage limits.")
        };
        return note_with(head, note, palette);
    }
    v_flex()
        .gap(px(12.))
        .child(head)
        .children(rows)
        .children(
            usage
                .filter(|detail| !detail.note.is_empty())
                .map(|detail| quiet(detail.note, palette)),
        )
        .children(banked(plan, palette))
        .into_any_element()
}

/// One limit: its name and share used, a bar of what is used, and when it resets.
fn limit_row(limit: &Limit, name: &str, now: i64, palette: Palette) -> Option<AnyElement> {
    let left = allowance::left(limit)?;
    let low = left <= LOW_ALLOWANCE;
    let reset = if limit.resets_at.is_some_and(|at| at <= now) {
        format!("A {name} limit just reset. Reading it again…")
    } else {
        allowance::reset_text(&Allowance { limit, left }, now, &chrono::Local)
    };
    Some(
        v_flex()
            .gap(px(6.))
            .child(
                h_flex()
                    .justify_between()
                    .gap(px(12.))
                    .child(allowance::limit_label(&limit.label))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(if low { palette.warning } else { palette.muted })
                            .child(format!("{}% used", 100 - left)),
                    ),
            )
            .child(bar((100 - left) as f32 / 100., low, palette))
            .child(quiet(reset, palette))
            .into_any_element(),
    )
}

/// The free limit resets banked on the plan (Codex).
fn banked(plan: &PlanUsage, palette: Palette) -> Option<AnyElement> {
    let resets = plan.resets.as_ref().filter(|resets| resets.available > 0)?;
    let count = match resets.available {
        1 => "1 free limit reset banked".to_string(),
        n => format!("{n} free limit resets banked"),
    };
    Some(quiet(count, palette).into_any_element())
}

fn header(title: &str, account: Option<&str>, plan: Option<&str>, palette: Palette) -> AnyElement {
    h_flex()
        .justify_between()
        .gap(px(8.))
        .child(
            v_flex()
                .min_w(px(0.))
                .child(div().font_weight(FontWeight::MEDIUM).child(title.to_string()))
                .children(account.map(|account| {
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(palette.faint)
                        .child(account.to_string())
                })),
        )
        .children(plan.map(|plan| {
            div()
                .flex_none()
                .px(px(6.))
                .rounded(px(4.))
                .border_1()
                .border_color(palette.border)
                .text_size(px(11.))
                .text_color(palette.muted)
                .child(plan.to_string())
        }))
        .into_any_element()
}

fn note(title: String, text: String, palette: Palette) -> AnyElement {
    note_with(header(&title, None, None, palette), text, palette)
}

fn note_with(head: AnyElement, text: String, palette: Palette) -> AnyElement {
    v_flex()
        .gap(px(8.))
        .child(head)
        .child(quiet(text, palette))
        .into_any_element()
}

fn quiet(text: impl Into<SharedString>, palette: Palette) -> Div {
    div().text_size(px(12.)).text_color(palette.faint).child(text.into())
}

fn fact(term: &'static str, value: String, palette: Palette) -> Div {
    h_flex()
        .justify_between()
        .gap(px(12.))
        .child(div().text_color(palette.muted).child(term))
        .child(div().text_color(palette.foreground).child(value))
}

/// A track with what is used filled; amber when little is left. At least a sliver, so an unused limit still reads as
/// a bar.
fn bar(used: f32, low: bool, palette: Palette) -> Div {
    div().w_full().h(px(4.)).rounded(px(2.)).bg(palette.selected).child(
        div()
            .h_full()
            .rounded(px(2.))
            .bg(if low { palette.warning } else { palette.muted })
            .w(relative(used.clamp(0.02, 1.))),
    )
}

#[cfg(test)]
mod parts_tests {
    use core::prelude::v1::test;
    use nexus_workbench::allowance::Source;
    use nexus_workbench::event::SessionAgent;

    use super::{Parts, parts};

    #[test]
    fn a_plan_session_adds_the_nexus_budget_only_for_a_signed_in_person() {
        let plan = Source::Plan(SessionAgent::Claude);
        assert_eq!(parts(plan, true), Parts::PlanThenNexus);
        assert_eq!(parts(plan, false), Parts::Plan);
    }

    #[test]
    fn a_nexus_paid_session_shows_its_budget_once_with_the_separate_plans_note() {
        assert_eq!(parts(Source::Nexus, true), Parts::Nexus);
        assert!(Parts::Nexus.separate_note());
        assert!(!Parts::PlanThenNexus.separate_note());
    }
}

#[cfg(all(test, feature = "grok"))]
mod tests {
    use nexus_workbench::allowance::Source;
    use nexus_workbench::event::{RuntimeAccount, SessionConnection, Via};

    use super::composer_plan_source;

    #[test]
    fn checks_the_plan_reader_only_when_a_provider_plan_pays() {
        let api_key = SessionConnection {
            account: Some(RuntimeAccount {
                kind: "apiKey".into(),
                ..RuntimeAccount::default()
            }),
            ..SessionConnection::default()
        };
        let agent = crate::agents::grok_for_test();
        assert!(matches!(
            composer_plan_source(agent, Via::Subscription, None),
            Some((Source::Plan(payer), None)) if payer == agent
        ));
        assert!(matches!(
            composer_plan_source(agent, Via::Nexus, None),
            Some((Source::Nexus, None))
        ));
        assert!(composer_plan_source(agent, Via::Subscription, Some(&api_key)).is_none());
    }
}
