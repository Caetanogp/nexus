//! The seats an invitation needs, in an organization whose seats have a limit.
//!
//! A pending invitation holds a seat. When the invitations to send need more seats than are free, the dry run of
//! `POST /v1/orgs/invitations` says how many ([`InviteSeats`]). A caller who may buy seats confirms the purchase and
//! sends again with `addSeats`; anyone else is told who can add seats. A real send that finds no free seat answers
//! 409 [`NO_FREE_SEAT`] with the same numbers in `error.nexus`.
//!
//! The words are here so that the desktop and the CLI say the same thing.

use serde::Deserialize;
use serde_json::Value;

use crate::billing::money;
use crate::error::{CoreError, Error};
use crate::lenient::{lenient, object};

/// 409: no seat is free for the invitation or the join. `error.nexus` has the numbers ([`InviteSeats`]).
pub const NO_FREE_SEAT: &str = "no_free_seat";
/// 403: `addSeats` from a caller who cannot buy seats (an admin without billing).
pub const SEATS_NEED_BILLING: &str = "seats_need_billing";
/// 402: the card was declined for the seats.
pub const PAYMENT_FAILED: &str = "payment_failed";
/// 400: more seats than the members and the pending invitations. `error.nexus` has `max`.
pub const TOO_MANY_SEATS: &str = "too_many_seats";
/// The permission in `GET /v1/tenants/me` that lets a caller buy seats.
pub const BILLING_PERMISSION: &str = "org.billing";

/// An admin without billing.
pub const ASK_OWNER: &str = "No seat is free. Ask an owner to add seats.";
/// Seats that Nexus sets (`source: "grant"`).
pub const CONTACT_US: &str = "Your plan's seats are all in use. Contact us to add seats.";
/// An owner or billing manager whose paid plan cannot add seats now (`canBuy: false`).
pub const CHECK_BILLING: &str = "Your plan can't add seats right now. Check Billing.";
/// A join (an invitation link, a domain, a recovery) refused because no seat is free.
pub const JOIN_FULL: &str = "This organization has no free seat. Ask its owner to add one.";
/// The seat stepper at its top, and 400 [`TOO_MANY_SEATS`].
pub const AT_MOST: &str = "Invite people to add seats.";

/// The dry run's `seats`, or `error.nexus` of a 409 [`NO_FREE_SEAT`] (which has no prices).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteSeats {
    #[serde(default, deserialize_with = "lenient")]
    pub limit: Option<u32>,
    #[serde(default, deserialize_with = "lenient")]
    pub free: u32,
    #[serde(default, deserialize_with = "lenient")]
    pub pending: u32,
    #[serde(default, deserialize_with = "lenient")]
    pub available: u32,
    /// The seats to buy before the invitations can go.
    #[serde(default, deserialize_with = "lenient")]
    pub needed: u32,
    #[serde(default, deserialize_with = "lenient")]
    pub can_buy: bool,
    /// A seat's price for one `interval`, as a decimal string.
    #[serde(default, deserialize_with = "money")]
    pub per_seat_usd: Option<String>,
    /// What the `needed` seats cost today, prorated, as a decimal string.
    #[serde(default, deserialize_with = "money")]
    pub amount_due_usd: Option<String>,
    /// `month` or `year`.
    #[serde(default, deserialize_with = "lenient")]
    pub interval: Option<String>,
}

/// The dry run's `seats`: `None` with no seat limit, or from a Gateway that does not send it.
pub fn dry_run_seats(answer: &Value) -> Option<InviteSeats> {
    answer.get("seats").and_then(object)
}

/// The seats a real send bought (`seatsAdded`).
pub fn seats_added(answer: &Value) -> u32 {
    answer.get("seatsAdded").and_then(Value::as_u64).unwrap_or(0) as u32
}

/// A refusal's code, when Gateway answered.
pub fn code(error: &Error) -> Option<&str> {
    match error {
        Error::Core(error) => error.code.as_deref(),
        Error::Transport(_) => None,
    }
}

/// The numbers of a 409 [`NO_FREE_SEAT`]; `None` for any other error.
pub fn shortfall(error: &CoreError) -> Option<InviteSeats> {
    if error.status != 409 || error.code.as_deref() != Some(NO_FREE_SEAT) {
        return None;
    }
    let mut seats: InviteSeats = error.details.as_ref().and_then(object).unwrap_or_default();
    seats.needed = seats.needed.max(1);
    Some(seats)
}

/// What to do before a real send.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Enough seats are free: send.
    Send,
    /// The caller may buy the seats: ask, then send with `addSeats`.
    Buy(InviteSeats),
    /// Nobody here can buy them: say why, and send nothing.
    Blocked(&'static str),
}

/// The step for `seats` (the dry run's, or a refusal's). `can_bill`: the caller holds [`BILLING_PERMISSION`].
/// `grant`: Nexus sets the seats (`GET /v1/orgs/seats` says `source: "grant"`).
pub fn step(seats: Option<&InviteSeats>, can_bill: bool, grant: bool) -> Step {
    match seats {
        None => Step::Send,
        Some(seats) if seats.needed == 0 => Step::Send,
        Some(seats) if can_bill && seats.can_buy => Step::Buy(seats.clone()),
        Some(_) => Step::Blocked(blocked(can_bill, grant)),
    }
}

/// Why the caller cannot add seats: seats that Nexus sets mean contact Nexus; an owner or billing manager checks
/// Billing; anyone else asks an owner.
pub fn blocked(can_bill: bool, grant: bool) -> &'static str {
    if grant {
        CONTACT_US
    } else if can_bill {
        CHECK_BILLING
    } else {
        ASK_OWNER
    }
}

/// `1 seat`, `2 seats`.
pub fn seats(count: u32) -> String {
    format!("{count} {}", if count == 1 { "seat" } else { "seats" })
}

/// The buy dialog's title: `Add a seat to invite`, `Add 2 seats to invite`.
pub fn buy_title(needed: u32) -> String {
    if needed == 1 {
        "Add a seat to invite".into()
    } else {
        format!("Add {needed} seats to invite")
    }
}

/// The buy dialog's confirm button: `Add seat and invite`, `Add 2 seats and invite`.
pub fn buy_action(needed: u32) -> String {
    if needed == 1 {
        "Add seat and invite".into()
    } else {
        format!("Add {needed} seats and invite")
    }
}

/// Who the invitations go to: the one email, else `3 people`.
pub fn who(emails: &[String]) -> String {
    match emails {
        [one] => one.clone(),
        many => format!("{} people", many.len()),
    }
}

/// The emails a dry run would invite (`would_invite`).
pub fn would_invite(answer: &Value) -> Vec<String> {
    answer
        .get("results")
        .and_then(Value::as_array)
        .map(|results| {
            results
                .iter()
                .filter(|result| result.get("status").and_then(Value::as_str) == Some("would_invite"))
                .filter_map(|result| result.get("email").and_then(Value::as_str).map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// The buy dialog's text: `Inviting ana@acme.com needs 1 more seat. Each seat is $5 a month. You pay $3.21 today,
/// prorated.` A part Gateway did not price is left out.
pub fn buy_body(who: &str, need: &InviteSeats) -> String {
    let needed = need.needed.max(1);
    let mut text = format!(
        "Inviting {who} needs {needed} more {}.",
        if needed == 1 { "seat" } else { "seats" }
    );
    if let (Some(price), Some(interval)) = (need.per_seat_usd.as_deref(), need.interval.as_deref()) {
        text.push_str(&format!(" Each seat is {} a {interval}.", price_text(price)));
    }
    match due(need) {
        Some(due) => text.push_str(&format!(" You pay {due} today, prorated.")),
        None => text.push_str(" You pay a prorated amount today."),
    }
    text
}

/// The CLI's question: `Add 1 seat for $3.21 today and invite? [y/N] `.
pub fn buy_question(need: &InviteSeats) -> String {
    let count = seats(need.needed.max(1));
    match due(need) {
        Some(due) => format!("Add {count} for {due} today and invite? [y/N] "),
        None => format!("Add {count} and invite? [y/N] "),
    }
}

/// What is due today, when it is more than nothing: `$3.21`.
pub fn due(need: &InviteSeats) -> Option<String> {
    let amount: f64 = need.amount_due_usd.as_deref()?.trim().parse().ok()?;
    (amount > 0.).then(|| format!("${amount:.2}"))
}

/// A price: `$5`, `$4.50`.
fn price_text(amount: &str) -> String {
    match amount.trim().parse::<f64>() {
        Ok(value) if value.fract() == 0. => format!("${value:.0}"),
        Ok(value) => format!("${value:.2}"),
        Err(_) => format!("${amount}"),
    }
}

#[cfg(test)]
#[path = "invite_seats_tests.rs"]
mod tests;
