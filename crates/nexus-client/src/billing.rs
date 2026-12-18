//! Gateway's billing routes: the organization's balance and how it pays, its receipts, the Stripe pages that take
//! a card or a payment, its plan and its seats.
//!
//! Each path is named once here. The caller sends the call with its own transport. The small answers (a Stripe link,
//! a purchase, a confirmed charge, the plan catalogue, a plan change, the seats) have typed shapes that read leniently, as the desktop's billing
//! page read the raw JSON: a field that is missing or has the wrong type reads as absent ([`read`]). The full
//! `GET /v1/billing` answer and its receipts keep their shapes with the app, which reads them into what the page shows.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde::de::{DeserializeOwned, Deserializer};
use serde_json::Value;

use crate::lenient::{lenient, objects, optional_object};
use crate::url::segment;

/// `GET`: the organization's balance, how it pays and what it costs. Owners only.
pub const SUMMARY: &str = "/v1/billing";
/// `GET`: the plans Gateway sells ([`Plans`]).
pub const PLANS: &str = "/v1/billing/plans";
/// `GET`: the organization's payments and monthly invoices, newest first.
pub const RECEIPTS: &str = "/v1/billing/receipts";
/// `POST`: Stripe's page that saves a card ([`Link`]).
pub const PAYMENT_METHOD: &str = "/v1/billing/payment-method";
/// `POST`: confirm again, on session, the usage charge the bank wants the cardholder to approve ([`Confirmation`]).
pub const CONFIRM_PAYMENT: &str = "/v1/billing/confirm-payment";
/// `POST`: Stripe's customer portal (cards, billing details, tax IDs) ([`Link`]).
pub const PORTAL: &str = "/v1/billing/portal";
/// `POST`: buy credits (`amountUsd`) ([`Purchase`]).
pub const CREDITS: &str = "/v1/billing/credits";
/// `PUT`: auto top-up (`enabled`, and `belowUsd` and `addUsd` to change them).
pub const AUTO_TOPUP: &str = "/v1/billing/auto-topup";
/// `PUT`: paying after the fact on the card (`enabled`, and `limitUsd` to change the monthly usage limit).
pub const AFTER_THE_FACT: &str = "/v1/billing/after-the-fact";
/// `POST`: Stripe Checkout that starts a plan (`plan`, `interval`, and `seats` for a per-seat plan) ([`Link`]).
pub const PLAN: &str = "/v1/billing/plan";
/// `POST`: change the plan, interval or seats (`plan`, `interval`, `seats`, `dryRun`) ([`PlanChange`]). Owners.
pub const PLAN_CHANGE: &str = "/v1/billing/plan/change";
/// `POST`: the seat count of the per-seat plan (`seats`, `dryRun`) ([`PlanChange`]). Owners.
pub const SEATS: &str = "/v1/billing/seats";
/// `POST`: the plan for after the free period (`plan`: `teams_plus`, `teams_pro` or `free`) ([`TrialChoice`]).
pub const TRIAL_CHOICE: &str = "/v1/billing/trial/choice";
/// `DELETE`: remove the additional payment method. Owners.
pub const ADDITIONAL_PAYMENT_METHOD: &str = "/v1/billing/payment-method/additional";
/// `POST`: the additional payment method becomes the primary, and the primary the additional. Owners.
pub const PROMOTE_ADDITIONAL: &str = "/v1/billing/payment-method/additional/promote";
/// `GET`: the organization's seats: the limit, how many are given out, the pending invitations, the most the owner can
/// buy, and each member with their seat ([`Seats`]).
/// Any member reads it.
pub const ORG_SEATS: &str = "/v1/orgs/seats";

/// `GET`: Stripe's page for one receipt ([`Link`]).
///
/// The id is encoded with only RFC 3986's unreserved characters left as they are, as the billing page always sent it.
pub fn receipt(id: &str) -> String {
    format!("{RECEIPTS}/{}", segment(id))
}

/// `PUT` gives the member a seat, `DELETE` takes it back. Owners and admins.
pub fn org_seat(user_id: &str) -> String {
    format!("{ORG_SEATS}/{}", segment(user_id))
}

/// Read an answer into its shape. An answer that is not an object reads as the empty shape.
pub fn read<T: DeserializeOwned + Default>(answer: &Value) -> T {
    crate::lenient::read(answer)
}

/// `GET`, with no sign-in: the price list Gateway sells, and the names of the plans it renamed ([`legacy_names`]).
pub const PLANS_CATALOG: &str = "/v1/plans/catalog";

/// [`PLANS_CATALOG`]'s `legacy_names`: an earlier plan key's name under the price list Gateway sells now, such as
/// `plus` read as "Lite". Gateway sends none until it sells a new list, so names change only when Gateway switches.
/// An answer this cannot read, or none, renames nothing.
pub fn legacy_names(answer: &Value) -> BTreeMap<String, String> {
    answer["legacy_names"]
        .as_object()
        .map(|names| {
            names
                .iter()
                .filter_map(|(key, name)| {
                    Some((key.clone(), name.as_str().filter(|name| !name.is_empty())?.to_string()))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A plan key as people read it: its name in `legacy_names` ([`legacy_names`]), else the key's words without the
/// price list's `v4` (`teams_pro` is "Teams Pro", `v4_teams_max` "Teams Max").
pub fn plan_name(plan: &str, legacy_names: &BTreeMap<String, String>) -> String {
    if let Some(name) = legacy_names.get(plan) {
        return name.clone();
    }
    let name = plan
        .split('_')
        .filter(|word| !word.is_empty() && *word != "v4")
        .map(|word| {
            let mut chars = word.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect::<String>())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ");
    if name.is_empty() { plan.to_string() } else { name }
}

/// A Stripe page to open in the browser: [`PAYMENT_METHOD`], [`PORTAL`] or a [`receipt`].
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Link {
    #[serde(default, deserialize_with = "lenient")]
    pub url: Option<String>,
}

/// `POST /v1/billing/confirm-payment`: `redirect` with the bank's page (`url`), else how the charge went
/// (`succeeded`, `processing`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Confirmation {
    #[serde(default, deserialize_with = "lenient")]
    pub status: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub url: Option<String>,
}

/// `POST /v1/billing/credits`: `credited` or `processing` with the amount, else Stripe's page to pay on (`url`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Purchase {
    #[serde(default, deserialize_with = "lenient")]
    pub status: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub url: Option<String>,
    /// A decimal string. An older Gateway sends a number, read here as its text.
    #[serde(default, deserialize_with = "money")]
    pub amount_usd: Option<String>,
}

/// `GET /v1/billing/plans`: the plans this kind of organization can take, cheapest a month first.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Plans {
    /// `personal` or `company`.
    #[serde(default, deserialize_with = "lenient")]
    pub audience: Option<String>,
    #[serde(default, deserialize_with = "objects")]
    pub plans: Vec<Plan>,
}

/// One plan of [`Plans`], priced by Stripe.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    /// The plan's key: `plus`, `pro`, `teams_plus`, `teams_pro`.
    #[serde(default, deserialize_with = "lenient")]
    pub plan: Option<String>,
    /// Stripe's product name.
    #[serde(default, deserialize_with = "lenient")]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub per_seat: bool,
    #[serde(default, deserialize_with = "lenient")]
    pub min_seats: Option<u32>,
    /// Cloud hours each month (per seat). Pricing v3 plans have some.
    #[serde(default, deserialize_with = "lenient")]
    pub included_hours: Option<u64>,
    #[serde(default, deserialize_with = "objects")]
    pub intervals: Vec<PlanPrice>,
}

/// One billing interval of a [`Plan`].
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanPrice {
    /// `month` or `year`.
    #[serde(default, deserialize_with = "lenient")]
    pub interval: Option<String>,
    /// The price for the interval (per seat for a per-seat plan); absent when Stripe gave an error.
    #[serde(default, deserialize_with = "money")]
    pub amount_usd: Option<String>,
    /// Included AI usage each month (per seat).
    #[serde(default, deserialize_with = "money")]
    pub included_usd: Option<String>,
}

/// `POST /v1/billing/plan/change` and `POST /v1/billing/seats`: what the change does, or would do with `dryRun`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanChange {
    /// `now` (prorated, invoiced at once) or `period_end`.
    #[serde(default, deserialize_with = "lenient")]
    pub when: Option<String>,
    /// When it applies (ISO 8601).
    #[serde(default, deserialize_with = "lenient")]
    pub at: Option<String>,
    /// What is invoiced now.
    #[serde(default, deserialize_with = "money")]
    pub amount_due_usd: Option<String>,
    /// The bank's page that completes the payment.
    #[serde(default, deserialize_with = "lenient")]
    pub url: Option<String>,
    /// The payment went through; Stripe's events and the allowance are still on their way.
    #[serde(default, deserialize_with = "lenient")]
    pub pending: bool,
}

/// `POST /v1/billing/trial/choice`: `checkout` is Stripe's page that saves a card, for a paid choice with none on file.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct TrialChoice {
    #[serde(default, deserialize_with = "optional_object")]
    pub checkout: Option<Link>,
}

/// `GET /v1/orgs/seats`. `limit: None`: no seat limit, so every member holds a seat.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Seats {
    #[serde(default, deserialize_with = "lenient")]
    pub limit: Option<u32>,
    /// `stripe` (bought with the plan) or `grant` (set by Nexus).
    #[serde(default, deserialize_with = "lenient")]
    pub source: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub assigned: u32,
    #[serde(default, deserialize_with = "lenient")]
    pub free: Option<u32>,
    /// Live invitations and pending team memberships: each holds a seat until it is accepted or expires.
    #[serde(default, deserialize_with = "lenient")]
    pub pending: Option<u32>,
    /// The most seats the owner can buy now (the members and the pending invitations); `None` when they cannot buy,
    /// or from a Gateway that does not send it.
    #[serde(default, deserialize_with = "lenient")]
    pub max: Option<u32>,
    /// The seats come from a Stripe plan that is not ending, and no contract sets them. `None` from an older Gateway.
    #[serde(default, rename = "canBuy", deserialize_with = "lenient")]
    pub can_buy: Option<bool>,
    #[serde(default, deserialize_with = "objects")]
    pub members: Vec<SeatMember>,
}

/// One member of [`Seats`].
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeatMember {
    #[serde(default, deserialize_with = "lenient")]
    pub user_id: String,
    #[serde(default, deserialize_with = "lenient")]
    pub email: String,
    #[serde(default, deserialize_with = "lenient")]
    pub name: String,
    #[serde(default, deserialize_with = "lenient")]
    pub holds_seat: bool,
}

// ------------------------------------------------------------------ Billing-only reads

/// Money as Gateway sends it: a decimal string, or a number from an older Gateway. Anything else reads as absent.
pub(crate) fn money<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::String(text) => Some(text),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    })
}

#[cfg(test)]
#[path = "billing_tests.rs"]
mod tests;
