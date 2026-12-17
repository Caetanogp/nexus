//! The usage card at the sidebar's foot. Its chevron switches it between the person's Nexus budget and their own agent
//! plans (`sidebar_plans.rs`); the pick is kept per device (`nexus_desktop_sidebar::usage_card`).
//!
//! The budget view, as Nexus UI's `SidebarBudget` (`shell.tsx`) draws it: always the person's
//! own figures, never the organization's budget, which owners and admins read in Usage. A member sees what is left for
//! them (`GET /v1/spend`). An owner or an admin sees their own month (`GET /v1/people/me/budget`): how much of their
//! limit is used, with a meter of it, or what they spent without one. A click opens Budgets.

use crate::i18n::tr;
use crate::ui::format::count;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use serde_json::Value;

use std::borrow::Cow;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use nexus_desktop_sidebar::usage_card::{self, CardView};
use nexus_workbench::event::SessionAgent;
use nexus_workbench::plans::PlanUsage;

use super::settings_registry::Dest;
use super::sidebar::Sidebar;
use super::{Workspace, glyph, sidebar_plans};
use crate::palette::Palette;
use crate::pay_notice::micros_text;

/// What the card shows, in micro-dollars.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Card {
    /// A member: what is left for them, and the day the cap that binds it resets.
    LeftForYou { left: i64, resets: Option<String> },
    /// An owner or an admin: their own month. `limit` and `left` are `None` without a limit of their own.
    Own {
        limit: Option<i64>,
        spent: i64,
        left: Option<i64>,
    },
}

/// A money field in micro-dollars: its decimal twin first, else the number. Money travels as a
/// decimal string, so it stays exact.
fn money(value: &Value, key: &str) -> Option<i64> {
    value[format!("{key}Decimal")]
        .as_str()
        .and_then(micros_text)
        .or_else(|| value[key].as_f64().map(|usd| (usd * 1_000_000.).round() as i64))
}

/// The card from `GET /v1/spend` and, for an owner or an admin, `GET /v1/people/me/budget`. `None` until what it needs
/// is read: an owner's card never falls back to the organization's budget.
pub(super) fn card(spend: &Value, own: Option<&Value>) -> Option<Card> {
    spend.as_object()?;
    let org = !spend["budgetUsd"].is_null() || !spend["budgetUsdDecimal"].is_null();
    if !org {
        return Some(Card::LeftForYou {
            left: money(spend, "remainingUsd").unwrap_or(0).max(0),
            resets: spend["resetsAt"].as_str().map(String::from),
        });
    }
    let own = own?;
    own.as_object()?;
    let limit = money(own, "limitUsd");
    Some(Card::Own {
        limit,
        spent: money(own, "spentUsd").unwrap_or(0),
        left: limit.map(|_| money(own, "remainingUsd").unwrap_or(0).max(0)),
    })
}

/// A whole number grouped by thousands: "1,234".
/// To the cent, rounded half up: "$9.03", "$1,234.00".
fn cents(micros: i64) -> String {
    let cents = (micros + 5_000).div_euclid(10_000);
    format!("${}.{:02}", count((cents / 100) as u64), cents % 100)
}

/// Whole dollars without cents ("$30"), else as [`cents`]: Nexus UI's `budgetText`.
fn budget_text(micros: i64) -> String {
    let rounded = (micros + 5_000).div_euclid(10_000);
    if rounded % 100 == 0 {
        format!("${}", count((rounded / 100) as u64))
    } else {
        cents(micros)
    }
}

/// "Dec 1": the day an RFC 3339 time falls on, in UTC, in the interface's language ("1 de dez.").
fn short_day(at: &str) -> Option<String> {
    use chrono::Datelike as _;
    let time = chrono::DateTime::parse_from_rfc3339(at)
        .ok()?
        .with_timezone(&chrono::Utc);
    let month = match time.month() {
        1 => tr("Jan"),
        2 => tr("Feb"),
        3 => tr("Mar"),
        4 => tr("Apr"),
        5 => tr("May"),
        6 => tr("Jun"),
        7 => tr("Jul"),
        8 => tr("Aug"),
        9 => tr("Sep"),
        10 => tr("Oct"),
        11 => tr("Nov"),
        _ => tr("Dec"),
    };
    Some(
        tr("{month} {day}")
            .replace("{month}", &month)
            .replace("{day}", &time.day().to_string()),
    )
}

/// " · resets Dec 1", after the caption's name.
fn resets_on(day: &str) -> String {
    format!(" · {}", tr("resets {day}").replace("{day}", day))
}

/// When person limits reset: the 1st of next month, 00:00 UTC.
fn next_month_start(now: chrono::DateTime<chrono::Utc>) -> String {
    use chrono::Datelike as _;
    let (year, month) = if now.month() == 12 {
        (now.year() + 1, 1)
    } else {
        (now.year(), now.month() + 1)
    };
    format!("{year:04}-{month:02}-01T00:00:00Z")
}

/// The card's words: the figure in bold, the rest of its line, the meter's share used, and the caption.
#[derive(Debug, PartialEq)]
pub(super) struct Words {
    pub figure: String,
    pub rest: String,
    pub used_share: Option<f32>,
    pub caption: String,
}

pub(super) fn words(card: &Card, now: chrono::DateTime<chrono::Utc>) -> Words {
    match card {
        Card::LeftForYou { left, resets } => {
            let name = tr("Your budget");
            Words {
                figure: budget_text(*left),
                rest: tr("left for you").into(),
                used_share: None,
                caption: match resets.as_deref().and_then(short_day) {
                    Some(day) => format!("{name}{}", resets_on(&day)),
                    None => name.into(),
                },
            }
        }
        Card::Own { limit, spent, left } => {
            let resets = short_day(&next_month_start(now))
                .map(|day| resets_on(&day))
                .unwrap_or_default();
            match (limit, left) {
                (Some(limit), Some(left)) => {
                    // Used is what the limit no longer has, so it agrees with Gateway's remaining figure.
                    let used = (*limit - *left).max(0);
                    Words {
                        figure: cents(used),
                        rest: tr("used of {limit}").replace("{limit}", &budget_text(*limit)),
                        used_share: Some(if *limit > 0 {
                            (used as f64 / *limit as f64).clamp(0., 1.) as f32
                        } else {
                            1.
                        }),
                        caption: format!("{}{resets}", tr("Your budget")),
                    }
                }
                _ => Words {
                    figure: cents(*spent),
                    rest: tr("spent this month").into(),
                    used_share: None,
                    caption: format!("{}{resets}", tr("No limit of your own")),
                },
            }
        }
    }
}

impl Workspace {
    /// The card above the person row: the person's Nexus budget, or their own agent plans. Its chevron switches
    /// between them (`nexus_desktop_sidebar::usage_card`). The Nexus view draws nothing until its figures are read.
    pub(super) fn render_sidebar_budget(
        &self,
        sb: &Sidebar,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let reading = self.sidebar_plan_reading();
        let shown = self.usage_card_shown(sb, &reading);
        let body = match shown {
            CardView::Nexus => {
                let card = card(
                    self.org_scope.entity.read(cx).spend()?,
                    self.org_scope.entity.read(cx).own_budget(),
                )?;
                nexus_body(words(&card, chrono::Utc::now()), palette)
            }
            CardView::Plans => {
                let reading = reading.as_ref().map(|read| read.as_deref().map_err(|_| ()));
                div().child(sidebar_plans::render(
                    sidebar_plans::plans_card(reading, crate::code::now_ms()),
                    palette,
                ))
            }
        };
        // The view the chevron brings in fades in over `motion::UI`; a launch and less motion show it in place.
        let switches = sb.usage_card.switches();
        let body = if switches == 0 || cx.reduce_motion() {
            body.into_any_element()
        } else {
            crate::motion::fade_in(body, ElementId::NamedInteger("sidebar-usage".into(), switches as u64))
                .into_any_element()
        };
        let tip = match shown {
            CardView::Nexus => "Show plan usage",
            CardView::Plans => "Show Nexus usage",
        };
        let switch = div()
            .id("sidebar-usage-switch")
            .debug_selector(|| "sidebar-usage-switch".into())
            .flex_none()
            .size(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(crate::tokens::radius::CONTROL))
            .cursor_pointer()
            .hover(|style| style.bg(palette.hover))
            .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.switch_usage_card(shown, cx);
            }))
            .child(glyph(Lucide::ChevronsUpDown, palette.icon).size(px(14.)));
        Some(
            div()
                .px(px(8.))
                .pb(px(4.))
                .child(
                    h_flex()
                        .id("sidebar-budget")
                        .debug_selector(|| "sidebar-budget".into())
                        .items_start()
                        .gap(px(4.))
                        .pl(px(12.))
                        .pr(px(6.))
                        .py(px(10.))
                        .rounded(px(12.))
                        .bg(palette.hover)
                        .cursor_pointer()
                        .hover(|style| style.bg(palette.selected))
                        .on_click(cx.listener(move |this, _, window, cx| match shown {
                            CardView::Nexus => this.open_dest(Dest::Budgets, window, cx),
                            CardView::Plans => this.open_native(crate::pages::PageId::Subscriptions, window, cx),
                        }))
                        .child(div().flex_1().min_w(px(0.)).child(body))
                        .child(switch),
                )
                .into_any_element(),
        )
    }

    /// The chevron was pressed while the card showed `shown`: show the other view and keep the pick. The plans view
    /// asks for a reading when the last one is older than a minute, as the composer's gauge does when it opens.
    fn switch_usage_card(&mut self, shown: CardView, cx: &mut Context<Self>) {
        let next = self.sidebar.edit(cx, |sidebar, cx| {
            cx.notify();
            sidebar.usage_card.switch(shown)
        });
        if next == CardView::Plans {
            self.probe_plans(cx);
        }
    }

    /// This computer's plans as last read: the composer's probe when it reads here, else what the plan book kept of
    /// each agent's own login. None while nothing was read.
    fn sidebar_plan_reading(&self) -> Option<Result<Cow<'_, [PlanUsage]>, ()>> {
        if let Some(reading) = self.plan_probe.local_reading() {
            return Some(reading.as_deref().map(Cow::Borrowed).map_err(|_| ()));
        }
        let kept: Vec<PlanUsage> = crate::agents::plan_agents()
            .into_iter()
            .filter_map(|agent| crate::plan_book::current(agent, &None))
            .collect();
        (!kept.is_empty()).then_some(Ok(Cow::Owned(kept)))
    }

    /// The newest sessions (at most `usage_card::RECENT`, in no order): each one's agent, and whether the person's own
    /// plan pays for it.
    fn recent_runs(&self) -> Vec<(SessionAgent, bool)> {
        let mut runs: Vec<(i64, SessionAgent, bool)> = self
            .projects
            .iter()
            .flat_map(|project| project.sessions.iter())
            .map(|session| (session.acted_at, session.agent, session.plan_billed()))
            .collect();
        if runs.len() > usage_card::RECENT {
            runs.select_nth_unstable_by_key(usage_card::RECENT, |run| std::cmp::Reverse(run.0));
            runs.truncate(usage_card::RECENT);
        }
        runs.into_iter().map(|(_, agent, billed)| (agent, billed)).collect()
    }

    /// The view the card shows: the person's pick, else the default from the plans read and the newest sessions.
    fn usage_card_shown(&self, sb: &Sidebar, reading: &Option<Result<Cow<'_, [PlanUsage]>, ()>>) -> CardView {
        sb.usage_card.shown(|| {
            let plans = match reading {
                Some(Ok(plans)) => Some(&**plans),
                _ => None,
            };
            usage_card::default_view(plans, self.recent_runs())
        })
    }

    /// Tests: what the usage card shows now.
    #[cfg(test)]
    pub(super) fn usage_card_view(&self, cx: &App) -> CardView {
        self.usage_card_shown(self.sidebar.state(cx), &self.sidebar_plan_reading())
    }
}

/// The Nexus view: the figure in bold and the rest of its line, the meter, and the caption.
fn nexus_body(words: Words, palette: Palette) -> Div {
    v_flex()
        .gap(px(8.))
        .child(
            div().truncate().text_size(px(12.)).text_color(palette.muted).child(
                div()
                    .flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(palette.foreground)
                            .child(words.figure),
                    )
                    .child(words.rest),
            ),
        )
        .children(
            words
                .used_share
                .map(|share| sidebar_plans::meter(share, false, palette)),
        )
        .child(
            div()
                .truncate()
                .text_size(px(12.))
                .text_color(palette.faint)
                .child(words.caption),
        )
}

#[cfg(test)]
#[path = "sidebar_usage_card_tests.rs"]
mod usage_card_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use serde_json::json;

    fn at(text: &str) -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::parse_from_rfc3339(text)
            .unwrap()
            .with_timezone(&chrono::Utc)
    }

    const ORG: &str =
        r#"{"budgetUsd":30,"budgetUsdDecimal":"30.000000","remainingUsd":9.03,"remainingUsdDecimal":"9.030000"}"#;

    #[test]
    fn an_owner_sees_their_own_month_never_the_organizations_budget() {
        let spend: Value = serde_json::from_str(ORG).unwrap();
        let own =
            json!({"limitUsdDecimal": "50.000000", "spentUsdDecimal": "12.500000", "remainingUsdDecimal": "37.500000"});
        let card = card(&spend, Some(&own)).unwrap();
        assert_eq!(
            card,
            Card::Own {
                limit: Some(50_000_000),
                spent: 12_500_000,
                left: Some(37_500_000)
            }
        );
        let said = words(&card, at("2026-11-12T10:00:00Z"));
        assert_eq!(said.figure, "$12.50");
        assert_eq!(said.rest, "used of $50");
        assert_eq!(said.caption, "Your budget · resets Dec 1");
        assert_eq!(said.used_share, Some(0.25));
        assert!(!format!("{said:?}").contains("$30"));
    }

    #[test]
    fn an_owner_without_a_limit_sees_what_they_spent() {
        let spend: Value = serde_json::from_str(ORG).unwrap();
        let own = json!({"limitUsd": null, "spentUsd": 20.97, "remainingUsd": null});
        let card = card(&spend, Some(&own)).unwrap();
        let said = words(&card, at("2026-12-31T23:59:00Z"));
        assert_eq!(
            (said.figure.as_str(), said.rest.as_str()),
            ("$20.97", "spent this month")
        );
        assert_eq!(said.caption, "No limit of your own · resets Jan 1");
        assert_eq!(said.used_share, None);
    }

    #[test]
    fn an_owner_card_waits_for_their_own_month() {
        let spend: Value = serde_json::from_str(ORG).unwrap();
        assert_eq!(card(&spend, None), None);
    }

    #[test]
    fn a_member_sees_what_is_left_for_them() {
        let spend = json!({"remainingUsdDecimal": "1.250000", "resetsAt": "2026-12-01T00:00:00Z", "scope": "own"});
        let card = card(&spend, None).unwrap();
        let said = words(&card, at("2026-11-12T10:00:00Z"));
        assert_eq!((said.figure.as_str(), said.rest.as_str()), ("$1.25", "left for you"));
        assert_eq!(said.caption, "Your budget · resets Dec 1");
    }
}
