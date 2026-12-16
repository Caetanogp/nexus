//! The free period a partner code gives: one status card at the top of Billing with the plan, the days left, the
//! included usage pooled across the seats, the seats and the card. From 7 days before it ends, owners choose the plan
//! for after it: keep the plan, move to the other paid plan, or drop to Free. A paid choice is confirmed first, and
//! with no card it goes on to the card setup. Nothing is charged before the end. A member reads the card only.

use super::*;
use plans::{Catalogue, Interval, plan_name};

pub(super) const ADD_CARD: &str = "Add card";
pub(super) const NO_CARD_LINE: &str = "Without a card, usage stops when these run out.";
pub(super) const CARD_LINE: &str = "Card on file · usage past these is billed";
pub(super) const MEMBER_LINE: &str = "Your admin manages billing.";
/// What keeps working when Nexus-run usage stops.
const KEEPS: &str = "Your own keys keep working.";
const DAY_MS: i64 = 86_400_000;
/// From this many days before the end, owners choose the plan after it.
pub(super) const CHOICE_DAYS: i64 = 7;

/// `GET /v1/billing`'s free period.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Trial {
    /// `teams_plus` or `teams_pro`.
    pub(super) plan: String,
    pub(super) seats: u32,
    pub(super) starts_at: String,
    pub(super) ends_at: String,
    /// A card is on file: it pays past the allowance, and a paid choice starts on it at the end.
    pub(super) has_card: bool,
    /// The plan chosen for after the end: `teams_plus`, `teams_pro` or `free`.
    pub(super) choice: Option<String>,
}

pub(super) fn parse_trial(value: &Value) -> Option<Trial> {
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(String::from);
    Some(Trial {
        plan: text("plan")?,
        seats: value.get("seats").and_then(Value::as_u64).unwrap_or(0) as u32,
        starts_at: text("startsAt")?,
        ends_at: text("endsAt")?,
        has_card: value.get("hasCard").and_then(Value::as_bool).unwrap_or(false),
        choice: text("choice"),
    })
}

impl Trial {
    /// The free period still runs at `now`.
    pub(super) fn running(&self, now: i64) -> bool {
        iso_ms(&self.ends_at).is_some_and(|ends| ends > now)
    }

    /// The other paid plan.
    fn other(&self) -> &'static str {
        if self.plan == "teams_plus" {
            "teams_pro"
        } else {
            "teams_plus"
        }
    }
}

/// The card's head: `Teams Plus · free until 1 Mar 2027`, `23 days left`, and how much of the period has gone (0 to 1).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Head {
    pub(super) title: String,
    pub(super) left: String,
    pub(super) elapsed: f32,
    pub(super) from: String,
    pub(super) to: String,
}

pub(super) fn head(trial: &Trial, now: i64) -> Head {
    let start = iso_ms(&trial.starts_at).unwrap_or(now);
    let end = iso_ms(&trial.ends_at).unwrap_or(now);
    let days = days_left(end, now);
    let span = end - start;
    Head {
        title: format!("{} · free until {}", plan_name(&trial.plan), day_label(&trial.ends_at)),
        left: match days {
            0 => "Ends today".into(),
            1 => "1 day left".into(),
            days => format!("{days} days left"),
        },
        elapsed: if span > 0 {
            ((now - start) as f32 / span as f32).clamp(0., 1.)
        } else {
            1.
        },
        from: short_day(&trial.starts_at),
        to: short_day(&trial.ends_at),
    }
}

/// Started days left: the last day is 1.
fn days_left(end: i64, now: i64) -> i64 {
    ((end - now).max(0) + DAY_MS - 1) / DAY_MS
}

/// One meter of the included usage, pooled across the seats.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Meter {
    pub(super) ai: bool,
    pub(super) label: &'static str,
    /// `$7.40 of $20 used`, `212 of 400 hours`.
    pub(super) text: String,
    /// Used of included, 0 to 1.
    pub(super) share: f64,
}

/// Hours with one decimal at most: `212`, `1.5`.
pub(super) fn hours(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").map(String::from).unwrap_or(text)
}

pub(super) fn meters(allowance: Option<&Allowance>) -> Vec<Meter> {
    let mut meters = Vec::new();
    let Some(allowance) = allowance else {
        return meters;
    };
    if let (Some((used, _)), Some(included)) = (&allowance.ai, &allowance.ai_included)
        && number(included) > 0.
    {
        meters.push(Meter {
            ai: true,
            label: "AI",
            text: format!("{} of {} used", money(used), money(included)),
            share: (number(used) / number(included)).min(1.),
        });
    }
    if let (Some((used, _)), Some(included)) = (allowance.cloud, allowance.cloud_included)
        && included > 0.
    {
        meters.push(Meter {
            ai: false,
            label: "Cloud hours",
            text: format!("{} of {} hours", hours(used), hours(included)),
            share: (used / included).min(1.),
        });
    }
    meters
}

/// How urgent the card reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Tone {
    Calm,
    /// 80% or more used with no card.
    Warn,
    /// Used up with no card: that usage stopped.
    Stopped,
}

/// The card's tone and the line that leads it. With a card, usage past the allowance is billed, so it stays calm.
pub(super) fn tone(trial: &Trial, meters: &[Meter]) -> (Tone, Option<String>) {
    if trial.has_card || meters.is_empty() {
        return (Tone::Calm, None);
    }
    let full: Vec<&Meter> = meters.iter().filter(|meter| meter.share >= 1.).collect();
    if !full.is_empty() {
        let what = match full.as_slice() {
            [one] if one.ai => "AI usage",
            [_] => "Cloud usage",
            _ => "Usage",
        };
        return (Tone::Stopped, Some(format!("{what} stopped. {KEEPS}")));
    }
    let percent = meters
        .iter()
        .map(|meter| (meter.share * 100.).floor() as u32)
        .max()
        .unwrap_or(0)
        .min(100);
    if percent >= 80 {
        (Tone::Warn, Some(format!("You've used {percent}% of what's included.")))
    } else {
        (Tone::Calm, None)
    }
}

/// `Seats: 8 of 10 in use`, or `Seats: 10` when the members are not known.
pub(super) fn seats_line(seats: u32, in_use: Option<u32>) -> String {
    match in_use {
        Some(in_use) => format!("Seats: {} of {seats} in use", in_use.min(seats)),
        None => format!("Seats: {seats}"),
    }
}

/// Where the choice of the plan after the period stands.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Stage {
    /// More than 7 days left and no choice yet, or the period ended.
    None,
    Choose,
    Chosen(String),
}

pub(super) fn stage(trial: &Trial, now: i64) -> Stage {
    let Some(end) = iso_ms(&trial.ends_at).filter(|end| *end > now) else {
        return Stage::None;
    };
    match &trial.choice {
        Some(choice) => Stage::Chosen(choice.clone()),
        None if days_left(end, now) <= CHOICE_DAYS => Stage::Choose,
        None => Stage::None,
    }
}

/// A paid plan's month for the period's seats, from the catalogue: a seat's price, the total, and what a seat includes.
struct MonthPrice {
    seat: String,
    total: String,
    included: String,
    hours: u64,
}

fn month_price(plan: &str, seats: u32, catalogue: Option<&Catalogue>) -> Option<MonthPrice> {
    let entry = catalogue?.find(plan)?;
    let month = entry.prices.iter().find(|price| price.interval == Interval::Month)?;
    let amount = month.amount.as_deref()?;
    Some(MonthPrice {
        seat: money(amount),
        total: money(&format!("{:.2}", number(amount) * f64::from(seats))),
        included: month.included.clone(),
        hours: entry.included_hours,
    })
}

fn seats_text(seats: u32) -> String {
    format!("{seats} {}", if seats == 1 { "seat" } else { "seats" })
}

/// `From 1 Mar: Teams Plus, $50 a month`, or `From 1 Mar: Free`.
pub(super) fn chosen_line(trial: &Trial, choice: &str, catalogue: Option<&Catalogue>) -> String {
    let from = format!("From {}", short_day(&trial.ends_at));
    if choice == "free" {
        return format!("{from}: Free");
    }
    match month_price(choice, trial.seats, catalogue) {
        Some(price) => format!("{from}: {}, {} a month", plan_name(choice), price.total),
        None => format!("{from}: {}", plan_name(choice)),
    }
}

/// Said beside the plan cards until a choice is made.
pub(super) fn no_choice_line(trial: &Trial) -> String {
    format!(
        "If you don't choose, you move to Free on {}.",
        short_day(&trial.ends_at)
    )
}

/// One of the three ways on.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ChoiceCard {
    /// `teams_plus`, `teams_pro` or `free`.
    pub(super) choice: String,
    pub(super) name: String,
    pub(super) current: bool,
    /// `$5 × 10 seats = $50 a month`, `$0`.
    pub(super) price: String,
    /// `from 1 Mar`.
    pub(super) from: Option<String>,
    pub(super) includes: String,
    pub(super) action: String,
    /// The confirm's one line; none for Free, which saves at once.
    pub(super) summary: Option<String>,
}

/// Keep the period's plan, move to the other paid plan, or drop to Free.
pub(super) fn choice_cards(trial: &Trial, catalogue: Option<&Catalogue>) -> Vec<ChoiceCard> {
    let from = short_day(&trial.ends_at);
    let paid = |plan: &str| {
        let price = month_price(plan, trial.seats, catalogue);
        let name = plan_name(plan);
        let mut parts = Vec::new();
        if let Some(price) = &price {
            if number(&price.included) > 0. {
                parts.push(format!("{} AI", money(&price.included)));
            }
            if price.hours > 0 {
                parts.push(format!("{} hours", price.hours));
            }
        }
        let current = plan == trial.plan;
        let mut summary = vec![name.clone(), seats_text(trial.seats)];
        if let Some(price) = &price {
            summary.push(format!("{} a month", price.total));
        }
        summary.push(format!("starts {from}"));
        summary.push("nothing charged before".into());
        ChoiceCard {
            choice: plan.into(),
            current,
            price: match &price {
                Some(price) => format!("{} × {} = {} a month", price.seat, seats_text(trial.seats), price.total),
                None => format!("Billed per seat each month, {}", seats_text(trial.seats)),
            },
            from: Some(format!("from {from}")),
            includes: if parts.is_empty() {
                "Included AI and cloud hours per seat, pooled".into()
            } else {
                format!("{} per seat, pooled", parts.join(" and "))
            },
            action: if current {
                format!("Keep {name}")
            } else {
                format!("Move to {name}")
            },
            summary: Some(summary.join(" · ")),
            name,
        }
    };
    vec![
        paid(&trial.plan),
        paid(trial.other()),
        ChoiceCard {
            choice: "free".into(),
            name: "Free".into(),
            current: false,
            price: "$0".into(),
            from: None,
            includes: format!("Included AI and cloud hours end on {from}."),
            action: "Drop to Free".into(),
            summary: None,
        },
    ]
}
