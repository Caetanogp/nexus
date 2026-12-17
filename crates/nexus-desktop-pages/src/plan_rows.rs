//! A plan's logins as rows of the gauge's popover (`nexus_desktop_ui::gauge_popover`): which logins a surface lists,
//! the meters and reset line of each, and the "Switch accounts automatically" row. New session's gauge (the app's
//! `account_chip.rs`) and a bot's gauge (`bots/pay_strip.rs`) list the same logins with the same parts.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::gauge_popover::{Click, Meter};
use nexus_desktop_ui::menu::menu_item_hover;
use nexus_workbench::event::SessionAgent;
use nexus_workbench::plans::{Limit, PlanUsage};

use crate::palette::Palette;
use crate::subscriptions::{self, LOW_LEFT};

/// The logins a gauge offers: the agent's signed-in logins, one per email. Of two folders signed in to one email, the
/// one new sessions start on stays, so the list always holds that one.
pub fn account_choices(plans: &[PlanUsage], agent: SessionAgent) -> Vec<&PlanUsage> {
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

/// The two limits a row shows: the session's and the week's.
fn row_limits(plan: &PlanUsage) -> impl Iterator<Item = &Limit> {
    ["Session", "Weekly"]
        .into_iter()
        .filter_map(|label| plan.limits.iter().find(|limit| limit.label == label))
}

/// A row's meters: what its session and its week have used, amber when little is left.
pub fn meters(plan: &PlanUsage) -> Vec<Meter> {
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
pub fn resets_line(plan: &PlanUsage, now: i64) -> Option<String> {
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

/// "Used up until today at 3:50 PM" when the session's or the week's limit is used up: the last of those to reset.
/// None while the login has some left.
pub fn used_up_line(plan: &PlanUsage, now: i64) -> Option<String> {
    let spent: Vec<&Limit> = row_limits(plan)
        .filter(|limit| subscriptions::used_pct(limit) >= 100)
        .collect();
    if spent.is_empty() {
        return None;
    }
    let until = spent
        .iter()
        .filter_map(|limit| limit.resets_at)
        .filter(|at| *at > now)
        .max();
    Some(match until {
        Some(at) => format!(
            "Used up until {}",
            nexus_workbench::limit_stop::resets_on(at, now, &chrono::Local)
        ),
        None => "Used up".into(),
    })
}

/// "Switch accounts automatically", with `caption` under it. The whole row toggles: a bigger target than the switch
/// alone. `on` is the setting now; `click` flips it.
pub fn switching_row(id: &'static str, on: bool, caption: String, click: Click, palette: Palette) -> AnyElement {
    h_flex()
        .id(id)
        .debug_selector(move || id.into())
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
        .child(crate::ui::switch(
            SharedString::from(format!("{id}-switch")),
            on,
            false,
            palette,
        ))
        .on_click(move |event, window, cx| click(event, window, cx))
        .into_any_element()
}
