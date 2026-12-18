//! The plans, as cards on Billing: the catalogue Stripe prices, the plan the organization holds, and the words each
//! card shows. Without a plan, Subscribe opens Stripe Checkout in the browser. On one, a card switches to another plan
//! through a plan change, which first says what it charges now and when it applies. Plans with cloud hours only: a plan
//! with no included cloud hours is a legacy one, and no card shows it.

use std::cell::RefCell;
use std::collections::BTreeMap;

use super::*;
use nexus_client::billing as wire;

/// A billing interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Interval {
    Month,
    Year,
}

impl Interval {
    pub(super) fn parse(text: &str) -> Option<Interval> {
        match text {
            "month" => Some(Interval::Month),
            "year" => Some(Interval::Year),
            _ => None,
        }
    }

    /// As Gateway names it, and as the cards say it: `month`, `year`.
    pub(super) fn word(self) -> &'static str {
        match self {
            Interval::Month => "month",
            Interval::Year => "year",
        }
    }

    /// `monthly`, `yearly`.
    pub(super) fn adverb(self) -> &'static str {
        match self {
            Interval::Month => "monthly",
            Interval::Year => "yearly",
        }
    }
}

/// A change Stripe applies when the period ends.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct PendingChange {
    pub(super) plan: String,
    pub(super) seats: u32,
    pub(super) at: String,
}

/// `GET /v1/billing`'s plan while its subscription still holds it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct LivePlan {
    pub(super) plan: String,
    pub(super) interval: Interval,
    pub(super) status: String,
    pub(super) seats: u32,
    /// When a cancelled plan ends; `None` while it renews. A cancelled plan does not change until it is renewed.
    pub(super) ends: Option<String>,
    pub(super) pending: Option<PendingChange>,
}

/// Stripe's statuses under which a subscription still holds its plan, paid or not.
const HOLDS_THE_PLAN: [&str; 6] = ["active", "trialing", "past_due", "unpaid", "incomplete", "paused"];

/// The plan of `GET /v1/billing`'s `plan`, or `None` without one or once its subscription is over.
pub(super) fn parse_plan(value: &Value) -> Option<LivePlan> {
    let status = value.get("status")?.as_str()?;
    if !HOLDS_THE_PLAN.contains(&status) {
        return None;
    }
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(String::from);
    let ends = text("cancelAt").or_else(|| {
        value
            .get("cancelAtPeriodEnd")
            .and_then(Value::as_bool)
            .filter(|cancelled| *cancelled)
            .and_then(|_| text("currentPeriodEnd"))
    });
    let pending = value
        .get("pendingChange")
        .filter(|change| change.is_object())
        .and_then(|change| {
            Some(PendingChange {
                plan: change.get("plan")?.as_str()?.into(),
                seats: change.get("seats").and_then(Value::as_u64).unwrap_or(0) as u32,
                at: change.get("at")?.as_str()?.into(),
            })
        });
    Some(LivePlan {
        plan: text("plan")?,
        interval: text("interval").and_then(|interval| Interval::parse(&interval))?,
        status: status.into(),
        seats: value.get("seats").and_then(Value::as_u64).unwrap_or(0) as u32,
        ends,
        pending,
    })
}

/// What a wait for a plan compares: its name, interval, seats and status; `none` without one.
pub(super) fn plan_key(plan: Option<&LivePlan>) -> String {
    plan.map(|plan| format!("{}:{}:{}:{}", plan.plan, plan.interval.word(), plan.seats, plan.status))
        .unwrap_or_else(|| "none".into())
}

/// The previous price list's plan keys.
const PREVIOUS_PLANS: [&str; 4] = ["plus", "pro", "teams_plus", "teams_pro"];

thread_local! {
    /// The plan catalogue's names for renamed plans (`GET /v1/plans/catalog`), as this page last read them. Empty
    /// until it reads them, and after a failed read: nothing is renamed then. The page reads, sets and renders them on
    /// the UI thread.
    static CATALOG_NAMES: RefCell<BTreeMap<String, String>> = const { RefCell::new(BTreeMap::new()) };
}

/// Keep the plan catalogue's names for [`plan_name`]. A failed read, or an answer without `legacy_names`, keeps the
/// names last read: none until a read succeeds.
pub(super) fn set_plan_names(answer: Option<&Value>) {
    let Some(answer) = answer.filter(|answer| answer["legacy_names"].is_object()) else {
        return;
    };
    let names = wire::legacy_names(answer);
    CATALOG_NAMES.with(|known| *known.borrow_mut() = names);
}

/// A plan's key as people read it, under the plan catalogue's names: `teams_pro` is "Teams Pro" until Gateway sells a
/// new price list that renames it, and `v4_teams_max` is "Teams Max". Cards name a plan by its key, not by Stripe's
/// product name, so every plan reads the same everywhere.
pub(crate) fn plan_name(plan: &str) -> String {
    CATALOG_NAMES.with(|names| wire::plan_name(plan, &names.borrow()))
}

/// A plan the page names: one of the previous price list or of the current one.
pub(super) fn named_plan(key: &str) -> bool {
    PREVIOUS_PLANS.contains(&key) || key.split('_').any(|word| word == "v4")
}

/// One interval's price of a catalogue plan.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Price {
    pub(super) interval: Interval,
    /// `None` when Stripe gave an error for it.
    pub(super) amount: Option<String>,
    pub(super) included: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct CatalogPlan {
    pub(super) key: String,
    pub(super) name: String,
    pub(super) per_seat: bool,
    pub(super) min_seats: u32,
    pub(super) included_hours: u64,
    pub(super) prices: Vec<Price>,
}

impl CatalogPlan {
    /// A plan this page sells: a current or previous plan, with cloud hours. Older plans have none.
    pub(super) fn sellable(&self) -> bool {
        self.included_hours > 0 && named_plan(&self.key)
    }

    fn price(&self, interval: Interval) -> Option<&Price> {
        self.prices.iter().find(|price| price.interval == interval)
    }
}

/// `GET /v1/billing/plans`: every plan this kind of organization can take.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Catalogue {
    /// A company's plans are per seat, for the whole organization.
    pub(super) company: bool,
    pub(super) plans: Vec<CatalogPlan>,
}

impl Catalogue {
    pub(super) fn read(answer: &wire::Plans) -> Catalogue {
        Catalogue {
            company: answer.audience.as_deref() == Some("company"),
            plans: answer
                .plans
                .iter()
                .filter_map(|plan| {
                    Some(CatalogPlan {
                        key: plan.plan.clone()?,
                        name: plan.name.clone().or_else(|| plan.plan.clone())?,
                        per_seat: plan.per_seat,
                        min_seats: plan.min_seats.unwrap_or(1),
                        included_hours: plan.included_hours.unwrap_or(0),
                        prices: plan
                            .intervals
                            .iter()
                            .filter_map(|price| {
                                Some(Price {
                                    interval: Interval::parse(price.interval.as_deref()?)?,
                                    amount: price.amount_usd.clone(),
                                    included: price.included_usd.clone().unwrap_or_else(|| "0".into()),
                                })
                            })
                            .collect(),
                    })
                })
                .collect(),
        }
    }

    /// The plans the cards show.
    pub(super) fn cards(&self) -> Vec<&CatalogPlan> {
        self.plans.iter().filter(|plan| plan.sellable()).collect()
    }

    pub(super) fn find(&self, key: &str) -> Option<&CatalogPlan> {
        self.plans.iter().find(|plan| plan.key == key)
    }

    /// The most a year saves over twelve months among the cards, in whole percent; 0 without one.
    pub(super) fn yearly_saving(&self) -> u32 {
        self.cards().into_iter().filter_map(yearly_saving).max().unwrap_or(0)
    }

    /// Some card has a price for both intervals, so the page offers the choice.
    pub(super) fn offers_intervals(&self) -> bool {
        self.cards().iter().any(|plan| plan.prices.len() > 1)
    }
}

/// The price a card shows for the picked interval: a plan with one interval shows that one (`only`).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct CardPrice {
    pub(super) interval: Interval,
    pub(super) amount: Option<String>,
    pub(super) included: String,
    pub(super) only: bool,
}

pub(super) fn card_price(plan: &CatalogPlan, interval: Interval) -> Option<CardPrice> {
    if let Some(price) = plan.price(interval) {
        return Some(CardPrice {
            interval,
            amount: price.amount.clone(),
            included: price.included.clone(),
            only: false,
        });
    }
    plan.prices.first().map(|price| CardPrice {
        interval: price.interval,
        amount: price.amount.clone(),
        included: price.included.clone(),
        only: true,
    })
}

/// How much less a year costs than twelve months, in whole percent; `None` without both prices or a saving.
pub(super) fn yearly_saving(plan: &CatalogPlan) -> Option<u32> {
    let amount = |interval| plan.price(interval)?.amount.as_deref().map(number);
    let (month, year) = (amount(Interval::Month)?, amount(Interval::Year)?);
    if month <= 0. || year <= 0. {
        return None;
    }
    let saving = ((1. - year / (12. * month)) * 100.).round();
    (saving > 0.).then_some(saving as u32)
}

/// A yearly price spread over its months: `$17`.
pub(super) fn per_month(year: &str) -> String {
    money(&format!("{:.2}", number(year) / 12.))
}

/// What a plan card asks Gateway for: the plan, the interval, and the seats of a per-seat plan.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct PlanChoice {
    pub(super) plan: String,
    pub(super) interval: Interval,
    pub(super) seats: Option<u32>,
}

impl PlanChoice {
    /// A card's choice: the interval the card bills, and for a per-seat plan the seats held now, else its minimum.
    pub(super) fn of(plan: &CatalogPlan, billed: Interval, live: Option<&LivePlan>) -> PlanChoice {
        PlanChoice {
            plan: plan.key.clone(),
            interval: billed,
            seats: plan
                .per_seat
                .then(|| live.map(|live| live.seats).unwrap_or(plan.min_seats)),
        }
    }

    pub(super) fn body(&self, dry_run: Option<bool>) -> Value {
        let mut body = json!({ "plan": self.plan, "interval": self.interval.word() });
        if let Some(seats) = self.seats {
            body["seats"] = json!(seats);
        }
        if let Some(dry_run) = dry_run {
            body["dryRun"] = json!(dry_run);
        }
        body
    }
}

/// What a card's button does.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum CardAction {
    /// No plan yet: Stripe Checkout.
    Subscribe,
    /// Another plan or interval: a priced preview first. The label names it.
    Switch(String),
    /// The plan held now.
    Here,
}

/// A card's state: whether it is the plan held now (`Current`), and what its button does.
pub(super) fn card_action(plan: &CatalogPlan, billed: Interval, live: Option<&LivePlan>) -> (bool, CardAction) {
    let Some(live) = live else {
        return (false, CardAction::Subscribe);
    };
    let current = live.plan == plan.key;
    if current && live.interval == billed {
        return (true, CardAction::Here);
    }
    let label = if current {
        format!("Switch to {}", billed.adverb())
    } else {
        format!("Switch to {}", plan_name(&plan.key))
    };
    (false, CardAction::Switch(label))
}

/// `$25 per seat per month`.
pub(super) fn price_line(plan: &CatalogPlan, price: &CardPrice) -> Option<String> {
    let amount = price.amount.as_deref()?;
    Some(format!(
        "{} {}per {}",
        money(amount),
        if plan.per_seat { "per seat " } else { "" },
        price.interval.word()
    ))
}

/// Under the price: an interval Stripe sells alone, or a yearly price a month.
pub(super) fn price_note(price: &CardPrice) -> Option<String> {
    let amount = price.amount.as_deref()?;
    if price.only {
        Some(format!("Billed {} only", price.interval.adverb()))
    } else if price.interval == Interval::Year {
        Some(format!("{} a month, billed yearly", per_month(amount)))
    } else {
        None
    }
}

/// `Includes 40 cloud hours and $20 of AI per seat each month`.
pub(super) fn included_line(plan: &CatalogPlan, price: &CardPrice) -> String {
    format!(
        "Includes {} cloud hours and {} of AI {}each month",
        plan.included_hours,
        money(&price.included),
        if plan.per_seat { "per seat " } else { "" }
    )
}

/// A per-seat card's seats: the seats bought, or the plan's minimum to start.
pub(super) fn card_seats_line(plan: &CatalogPlan, live: Option<&LivePlan>) -> String {
    let seats = |count: u32| format!("{count} {}", if count == 1 { "seat" } else { "seats" });
    match live.filter(|live| live.plan == plan.key) {
        Some(live) => format!(
            "{} purchased {}. Assign seats to members under Seats.",
            live.seats,
            if live.seats == 1 { "seat" } else { "seats" }
        ),
        None => format!(
            "Starts with {}. Assign seats to members under Seats.",
            seats(plan.min_seats)
        ),
    }
}

/// The line under the cards.
pub(super) fn plan_note(live: Option<&LivePlan>) -> &'static str {
    match live {
        Some(live) if live.pending.is_some() => {
            "Your current plan stays active until the scheduled change. Another switch replaces that change."
        }
        Some(live) if live.ends.is_some() => {
            "Your plan is cancelled. To change it, first renew it under Manage in Stripe."
        }
        Some(_) => {
            "A plan that costs more starts now, and the difference is charged today, prorated. One that costs less starts when the period ends."
        }
        None => {
            "Subscribe opens Stripe's secure checkout in your browser. Stripe keeps the card for each renewal. Cancel any time under Manage in Stripe."
        }
    }
}

/// A switch's preview: what it charges today, or the day it starts.
pub(super) fn change_preview(change: &wire::PlanChange) -> String {
    if change.when.as_deref() == Some("now") {
        format!(
            "{} today, prorated. The included usage grows at once.",
            cents(change.amount_due_usd.as_deref().unwrap_or("0"))
        )
    } else {
        format!(
            "Starts on {}, when the period ends. Nothing is charged now.",
            day_label(change.at.as_deref().unwrap_or(""))
        )
    }
}

/// Enterprise, for a company: sales-led, on a signed contract. No price and no Checkout.
pub(super) const ENTERPRISE: [&str; 4] = [
    "Enterprise",
    "Custom",
    "20 seats or more. On a signed contract, with usage invoiced each month.",
    "Talk to your Nexus contact",
];
