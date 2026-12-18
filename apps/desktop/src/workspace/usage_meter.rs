//! What the composer's plan has left, for the gauge's popover (`gauge.rs`): who pays for the session or draft and its
//! plan as read (`PlanRead`), and each limit of a plan with one login (the 5-hour, the weekly and each model's week).
//! Under the plan, a person signed in to Nexus sees their own Nexus budget (`nexus_budget.rs`); a Nexus-paid session
//! shows only that budget ([`parts`]).

use gpui_kit::SharedString;
use nexus_desktop_ui::gauge_popover::{GaugeBody, LimitLine, OnePlan};
use nexus_workbench::allowance::{self, Allowance, LOW_ALLOWANCE, Source};
use nexus_workbench::event::{SessionAgent, SessionConnection, Via};
use nexus_workbench::harness::harness;
use nexus_workbench::plans::{Limit, PlanUsage};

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
    pub(super) fn separate_note(self) -> bool {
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

/// A provider plan with one login: its name and account, then each limit; or why it cannot be read.
pub(super) fn plan_body(source: Source, read: PlanRead<'_>, now: i64) -> GaugeBody {
    let name = source.name();
    let title = format!("{name} plan");
    let note = |text: String| GaugeBody::Note {
        title: title.clone().into(),
        text: text.into(),
    };
    let plan = match read {
        PlanRead::Checking => return note(format!("Checking your {name} plan usage…")),
        PlanRead::Failed(error) => return note(format!("Could not read your {name} plan usage: {error}")),
        PlanRead::NotReported(agent) => return note(unreported_plan_note(agent)),
        PlanRead::Read(None) => return note(no_signed_in_note(source)),
        PlanRead::Read(Some(plan)) => plan,
    };
    // A Google Cloud sign-in is no Google AI plan: its badge names the project.
    let title: SharedString = if plan.google_cloud {
        "Antigravity".into()
    } else {
        title.into()
    };
    let mut one = OnePlan {
        title,
        account: plan.email.clone().map(Into::into),
        badge: plan.plan.clone().map(Into::into),
        limits: Vec::new(),
        notes: Vec::new(),
        extra: None,
    };
    if let Some(error) = &plan.error {
        one.notes
            .push(format!("Could not read your {name} plan usage: {error}").into());
        return GaugeBody::Limits(one);
    }
    let usage = crate::agents::ui(plan.agent).plan_usage_details(plan, now);
    if let Some(ref detail) = usage
        && !detail.has_limit
    {
        one.notes.push(detail.note.clone().into());
        return GaugeBody::Limits(one);
    }
    one.limits = plan
        .limits
        .iter()
        .filter_map(|limit| limit_line(limit, name, now))
        .collect();
    if one.limits.is_empty() {
        one.notes.push(if plan.google_cloud {
            nexus_workbench::plans::CLOUD_USAGE_NOTE.into()
        } else {
            format!("Your {name} plan reported no usage limits.").into()
        });
        return GaugeBody::Limits(one);
    }
    if let Some(detail) = usage.filter(|detail| !detail.note.is_empty()) {
        one.notes.push(detail.note.into());
    }
    GaugeBody::Limits(one)
}

/// One limit: its name and share used, and when it resets.
fn limit_line(limit: &Limit, name: &str, now: i64) -> Option<LimitLine> {
    let left = allowance::left(limit)?;
    let reset = if limit.resets_at.is_some_and(|at| at <= now) {
        format!("A {name} limit just reset. Reading it again…")
    } else {
        allowance::reset_text(&Allowance { limit, left }, now, &chrono::Local)
    };
    Some(LimitLine {
        label: allowance::limit_label(&limit.label).into(),
        used: 100 - left,
        low: left <= LOW_ALLOWANCE,
        reset: reset.into(),
    })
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
