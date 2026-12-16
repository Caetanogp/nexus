//! Seats: a company buys a number of seats on its per-seat plan and gives them to members. The owner buys or drops
//! seats with a priced preview; owners and admins give and take seats; a member reads whether they hold one. An
//! organization with no seat limit (its seats follow its members) shows no Seats section.

use super::*;
use nexus_client::billing::{PlanChange, SeatMember, Seats};
use plans::{Catalogue, Interval, LivePlan, card_price, plan_name};

/// Gateway takes at most this many seats.
pub(super) const MAX_SEATS: u32 = 1000;
/// Up to this many seats, the meter draws one cell per seat; past it, two bars.
pub(super) const CELLS_UP_TO: u32 = 40;

/// `Seats: 8 of 10 in use`, and `2 free` or `none free`.
pub(super) fn summary(seats: &Seats) -> (String, Option<String>) {
    let Some(limit) = seats.limit else {
        return (format!("Seats: {} in use", seats.assigned), None);
    };
    let free = seats.free.unwrap_or(limit.saturating_sub(seats.assigned));
    (
        format!("Seats: {} of {limit} in use", seats.assigned),
        Some(if free > 0 {
            format!("{free} free")
        } else {
            "none free".into()
        }),
    )
}

/// No seat is free to give.
pub(super) fn full(seats: &Seats) -> bool {
    seats
        .free
        .unwrap_or(seats.limit.unwrap_or(0).saturating_sub(seats.assigned))
        == 0
}

/// Members without a seat first, so an admin sees who waits; then by name.
pub(super) fn order(members: &[SeatMember]) -> Vec<SeatMember> {
    let label = |member: &SeatMember| who(member).to_lowercase();
    let mut rows = members.to_vec();
    rows.sort_by(|a, b| a.holds_seat.cmp(&b.holds_seat).then_with(|| label(a).cmp(&label(b))));
    rows
}

/// A member row's button. A member waiting for a seat, with none free, gets "Add seats" when the person can buy them.
pub(super) fn seat_action(working: bool, holds_seat: bool, buy_first: bool) -> &'static str {
    match (working, holds_seat) {
        (true, true) => "Removing…",
        (true, false) => "Giving…",
        (false, true) => "Remove seat",
        (false, false) if buy_first => "Add seats",
        (false, false) => "Give seat",
    }
}

/// A member's name, else their email.
pub(super) fn who(member: &SeatMember) -> &str {
    or(&member.name, &member.email)
}

/// What a member reads when they cannot change seats.
pub(super) fn self_text(holds_seat: bool) -> &'static str {
    if holds_seat {
        "You have a seat."
    } else {
        "You don't have a seat. An owner or admin can give you one."
    }
}

/// A seat's price for the plan held now, from the catalogue: the amount and the interval it bills.
pub(super) fn seat_price(live: Option<&LivePlan>, catalogue: Option<&Catalogue>) -> Option<(String, Interval)> {
    let live = live?;
    let entry = catalogue?.find(&live.plan).filter(|plan| plan.per_seat)?;
    let price = card_price(entry, live.interval)?;
    Some((price.amount?, price.interval))
}

/// `seats` seats at `amount` each: `$50`, `$12.50`.
pub(super) fn seats_cost(amount: &str, seats: u32) -> String {
    money(&format!("{:.2}", number(amount) * f64::from(seats)))
}

/// `Teams Plus · $5 a seat each month · $50 a month`; without a price, the plan's name only.
pub(super) fn plan_seat_line(plan: &str, price: Option<&(String, Interval)>, limit: u32) -> String {
    match price {
        None => plan_name(plan),
        Some((amount, interval)) => format!(
            "{} · {} a seat each {} · {} a {}",
            plan_name(plan),
            money(amount),
            interval.word(),
            seats_cost(amount, limit),
            interval.word()
        ),
    }
}

/// How far the owner may buy seats, from `GET /v1/orgs/seats`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Cap {
    /// An older Gateway: up to 1,000.
    Unknown,
    /// Up to the members and the pending invitations.
    At(u32),
    /// The seats cannot be bought here (a contract, a plan that ends); they can still go down.
    NoBuying,
}

impl Cap {
    pub(super) fn of(seats: &Seats) -> Cap {
        match (seats.can_buy, seats.max) {
            (Some(false), _) => Cap::NoBuying,
            (_, Some(max)) => Cap::At(max),
            _ => Cap::Unknown,
        }
    }
}

/// The stepper's range: never under the seats given out, the plan's minimum or 1. Never over Gateway's cap, or 1,000
/// from a Gateway that does not send one. A plan that already holds more seats keeps its count.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Bounds {
    pub(super) min: u32,
    pub(super) max: u32,
    assigned: u32,
    min_seats: u32,
    /// The top is Gateway's cap for buying seats.
    capped: bool,
}

pub(super) fn bounds(assigned: u32, min_seats: u32, current: u32, cap: Cap) -> Bounds {
    let min = assigned.max(min_seats).max(1);
    let (max, capped) = match cap {
        Cap::Unknown => (MAX_SEATS, false),
        Cap::At(max) => (max.max(current), true),
        Cap::NoBuying => (current, false),
    };
    Bounds {
        min,
        max: max.max(min),
        assigned,
        min_seats,
        capped,
    }
}

impl Bounds {
    /// Why the stepper stops going up at `target`, if Gateway's cap stops it.
    pub(super) fn why_not_more(&self, target: u32) -> Option<&'static str> {
        (self.capped && target >= self.max).then_some(nexus_client::invite_seats::AT_MOST)
    }

    /// Why the stepper stops going down at `target`, if it does.
    pub(super) fn why(&self, target: u32) -> Option<String> {
        if target > self.min {
            None
        } else if self.assigned >= self.min_seats && self.assigned > 0 {
            Some("Remove seats from members first.".into())
        } else {
            Some(format!("Your plan needs at least {}.", plural(self.min)))
        }
    }

    pub(super) fn clamp(&self, value: i64) -> u32 {
        value.clamp(i64::from(self.min), i64::from(self.max)) as u32
    }
}

pub(super) fn plural(count: u32) -> String {
    format!("{count} {}", if count == 1 { "seat" } else { "seats" })
}

/// `+2 seats` or `−2 seats` (a true minus sign).
pub(super) fn delta(current: u32, target: u32) -> String {
    let sign = if target > current { "+" } else { "−" };
    format!("{sign}{}", plural(target.abs_diff(current)))
}

/// What is invoiced now, when it is more than nothing.
pub(super) fn due(change: &PlanChange) -> Option<String> {
    change
        .amount_due_usd
        .as_deref()
        .filter(|due| number(due) > 0.)
        .map(cents)
}

/// The live preview under the stepper. Adding: `+2 seats → $60 a month. Today you pay $6.45 for the rest of this
/// period.` Removing: `−2 seats → $40 a month. Takes effect on 1 Mar. You keep 10 seats until then.` `change` is the
/// dry run's answer, `None` while it is on its way.
pub(super) fn preview(
    current: u32,
    target: u32,
    price: Option<&(String, Interval)>,
    change: Option<&PlanChange>,
) -> String {
    if target == current {
        return String::new();
    }
    let head = match price {
        Some((amount, interval)) => format!(
            "{} → {} a {}.",
            delta(current, target),
            seats_cost(amount, target),
            interval.word()
        ),
        None => format!("{}.", delta(current, target)),
    };
    let Some(change) = change else {
        return head;
    };
    if target > current {
        match due(change) {
            Some(due) => format!("{head} Today you pay {due} for the rest of this period."),
            None => format!("{head} You pay a prorated charge today."),
        }
    } else {
        format!(
            "{head} Takes effect on {}. You keep {} until then.",
            short_day(change.at.as_deref().unwrap_or("")),
            plural(current)
        )
    }
}

/// The confirm's title and button: `Add 2 seats`, `Remove 2 seats`.
pub(super) fn verb(current: u32, target: u32) -> String {
    format!(
        "{} {}",
        if target > current { "Add" } else { "Remove" },
        plural(target.abs_diff(current))
    )
}

/// What the page says once the seats changed.
pub(super) fn changed_note(target: u32, change: &PlanChange) -> String {
    if change.when.as_deref() == Some("now") {
        format!("Your plan has {} now.", plural(target))
    } else {
        format!(
            "Your plan drops to {} on {}.",
            plural(target),
            short_day(change.at.as_deref().unwrap_or(""))
        )
    }
}

/// What a refused seat change or assignment says, by Gateway's code.
pub(super) fn problem(code: Option<&str>) -> Option<&'static str> {
    Some(match code? {
        "seats_assigned" => "More seats are given out than that. Remove seats from members first.",
        "invalid_seats" => "That number of seats isn't allowed on your plan.",
        "payment_failed" => "The card was declined. Nothing changed.",
        "no_plan" => "Seats are bought with a plan. Pick a plan first.",
        "no_free_seat" => "No seat is free.",
        "too_many_seats" => nexus_client::invite_seats::AT_MOST,
        "not_a_member" => "This person is no longer a member.",
        "no_seat" => "This person has no seat.",
        _ => return None,
    })
}

/// A refused seat call as the page says it: the known words for its code, else `fallback` and Nexus's words.
pub(super) fn refusal(error: &nexus_client::Error, fallback: &str) -> String {
    let code = match error {
        nexus_client::Error::Core(error) => error.code.as_deref(),
        _ => None,
    };
    problem(code)
        .map(String::from)
        .unwrap_or_else(|| format!("{fallback} {}", plain(&error.to_string())).trim().to_string())
}

/// Gateway refused a seat because none is free.
pub(super) fn no_free_seat(error: &nexus_client::Error) -> bool {
    matches!(error, nexus_client::Error::Core(error) if error.code.as_deref() == Some("no_free_seat"))
}
