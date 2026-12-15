//! The Session fact's details: what the session cost and who spent it, how the agent runs, and the way to its
//! connection. The total also shows in the fold's head; who pays is in Environment.
use super::{fact_parts, model};
use crate::palette::Palette;
use crate::ui::format::{share_percent, usd_rounded_cents};
use crate::workspace::Workspace;
use crate::workspace::code_title::code_meter::permissions;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::crew_fold::Crew;
use nexus_workbench::event::{ThreadSummary, Via};

/// The fold's lines, for `crew` (the session's agents, once read) and its `summary`.
pub(super) fn session_details(
    crew: Option<&Crew>,
    summary: &ThreadSummary,
    p: Palette,
    cx: &mut Context<Workspace>,
) -> Vec<AnyElement> {
    let total = summary.cost_usd;
    // On the person's plan the dollar figures are only the agent's API-price estimate, which the plan does not charge:
    // the fold says the plan pays and leaves out the cost and who spent it.
    let plan = summary.plan_billed();
    let mut lines = vec![if plan {
        fact_parts::headline("Your plan".into(), "pays for this session".into(), None, p).into_any_element()
    } else {
        fact_parts::headline(usd_rounded_cents(total), "reported by the agent".into(), None, p).into_any_element()
    }];
    // Who spent it: the lead and each priced sub-agent in its route hue, the rest grey (`model::cost_shares`).
    let shares = if plan {
        Vec::new()
    } else {
        crew.map(|crew| model::cost_shares(crew, total)).unwrap_or_default()
    };
    if total > 0. && !shares.is_empty() {
        let color = |route: Option<usize>| route.map_or(p.faint, Palette::route);
        let bar: Vec<_> = shares
            .iter()
            .map(|share| ((share.usd / total) as f32, color(share.route)))
            .collect();
        lines.push(fact_parts::split_bar("crew-cost-bar", &bar, p).into_any_element());
        lines.push(
            v_flex()
                .w_full()
                .children(shares.into_iter().map(|share| {
                    fact_parts::legend_row(
                        color(share.route),
                        share.label,
                        usd_rounded_cents(share.usd),
                        share_percent(share.usd / total),
                        p,
                    )
                }))
                .into_any_element(),
        );
    }
    let text = |value: String| fact_parts::grid_value(None, value, false, false, p);
    lines.push(
        v_flex()
            .w_full()
            .gap_1()
            .child(fact_parts::grid_row(
                "Model",
                text(summary.model.clone().unwrap_or_else(|| "Organization default".into())),
                p,
            ))
            .child(fact_parts::grid_row(
                "Effort",
                text(summary.effort.map_or("Default", |effort| effort.as_str()).into()),
                p,
            ))
            .child(fact_parts::grid_row(
                "Permissions",
                text(permissions(summary.agent, summary.permission_mode).to_string()),
                p,
            ))
            .into_any_element(),
    );
    lines.push(
        fact_parts::hint(
            if summary.via == Via::Subscription {
                if summary.agent.configured_provider().is_some() {
                    "Model calls use the agent's configured provider."
                } else {
                    "Your plan pays for model calls; this is the agent's estimate."
                }
            } else {
                "Reported by the agent. Gateway billing is in Usage."
            },
            p,
        )
        .into_any_element(),
    );
    // The Connection pane's own button (`side_pane/connection.rs`): 28 px, a hover fill, its words and an arrow.
    lines.push(
        h_flex()
            .child(
                h_flex()
                    .id("agents-connection")
                    .debug_selector(|| "agents-connection".into())
                    .h(px(28.))
                    .px(px(10.))
                    .gap(px(6.))
                    .rounded(px(8.))
                    .bg(p.hover)
                    .cursor_pointer()
                    .hover(|style| style.bg(p.selected))
                    .child("Connection details")
                    .child(crate::pages::ui::icon(Lucide::ArrowUpRight, p.icon).size(px(14.)))
                    .on_click(cx.listener(|this, _, window, cx| this.show_connection(window, cx))),
            )
            .into_any_element(),
    );
    lines
}
