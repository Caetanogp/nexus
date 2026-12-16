//! The sidebar usage card's plans view (`sidebar_budget.rs` draws the card). It shows one line per connected agent
//! plan: the plan the composer's gauge reads for a new session, and its tightest shared limit. The limit is the one
//! the gauge and Settings › Subscriptions show. A reading that failed shows a short quiet line, never its error.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::allowance::{self, LOW_ALLOWANCE, Login};
use nexus_workbench::plans::PlanUsage;

use crate::palette::Palette;

/// One plan's line.
#[derive(Debug, PartialEq)]
pub(super) struct PlanLine {
    /// The plan's name: `Claude Max`, `ChatGPT Plus`.
    pub name: String,
    /// Whole percent used of its tightest limit; None when no limit was read.
    pub used: Option<i64>,
    /// The limit and when it resets (`5-hour limit · resets in 2 h`), or why there is no figure.
    pub caption: String,
    /// Little is left: the bar shows the warning colour, as the composer's gauge does.
    pub low: bool,
}

/// What the plans view says.
#[derive(Debug, PartialEq)]
pub(super) enum PlansCard {
    /// No figures: the reading runs, failed, or found no connected plan.
    Quiet(&'static str),
    Lines(Vec<PlanLine>),
}

/// The plans view from this computer's plan reading: None while none came, `Err` when it failed.
pub(super) fn plans_card(reading: Option<Result<&[PlanUsage], ()>>, now: i64) -> PlansCard {
    let plans = match reading {
        None => return PlansCard::Quiet("Checking plan usage…"),
        Some(Err(())) => return PlansCard::Quiet("Plan usage unavailable"),
        Some(Ok(plans)) => plans,
    };
    let lines: Vec<PlanLine> = crate::agents::plan_agents()
        .into_iter()
        .filter_map(|agent| allowance::plan_for(plans, agent, Login::NewSession, None))
        .map(|plan| line(plan, now))
        .collect();
    if lines.is_empty() {
        PlansCard::Quiet("No plan connected")
    } else {
        PlansCard::Lines(lines)
    }
}

fn line(plan: &PlanUsage, now: i64) -> PlanLine {
    let name = crate::pages::subscriptions::plan_name(plan);
    match allowance::limiting_for(Some(plan), None, now) {
        Some(limit) => {
            let label = allowance::limit_label(&limit.limit.label);
            PlanLine {
                name,
                used: Some(limit.used()),
                caption: match limit.limit.resets_at {
                    Some(at) => format!("{label} · resets in {}", allowance::resets_in(at, now)),
                    None => label,
                },
                low: limit.left <= LOW_ALLOWANCE,
            }
        }
        None => PlanLine {
            name,
            used: None,
            caption: "Usage unavailable".into(),
            low: false,
        },
    }
}

/// The plans view's body, as the Nexus view draws its own: a figure line, a meter and a caption for each plan.
pub(super) fn render(card: PlansCard, palette: Palette) -> AnyElement {
    let lines = match card {
        PlansCard::Quiet(text) => return quiet(text, palette).into_any_element(),
        PlansCard::Lines(lines) => lines,
    };
    v_flex()
        .gap(px(10.))
        .children(lines.into_iter().map(|line| {
            v_flex()
                .gap(px(6.))
                .child(
                    h_flex()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(13.))
                                .text_color(palette.foreground)
                                .child(line.name),
                        )
                        .children(line.used.map(|used| {
                            div()
                                .flex_none()
                                .text_size(px(12.))
                                .text_color(palette.muted)
                                .child(format!("{used}% used"))
                        })),
                )
                .children(line.used.map(|used| meter(used as f32 / 100., line.low, palette)))
                .child(quiet(line.caption, palette))
        }))
        .into_any_element()
}

/// The meter the Nexus view draws; amber when little is left, as the composer's gauge.
pub(super) fn meter(share: f32, low: bool, palette: Palette) -> Div {
    div().w_full().h(px(3.)).rounded(px(2.)).bg(palette.border).child(
        div()
            .h_full()
            .rounded(px(2.))
            .w(relative(share.clamp(0., 1.)))
            .bg(if low { palette.warning } else { palette.foreground }),
    )
}

fn quiet(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .truncate()
        .text_size(px(12.))
        .text_color(palette.faint)
        .child(text.into())
}

#[cfg(test)]
#[path = "sidebar_plans_tests.rs"]
mod tests;
