//! Gateway's code box: one route redeems a partner code and a promo code.
//!
//! A partner code makes its company, or joins the person to it ([`Redemption::org`]). A promo code gives the
//! organization the person calls from credit, plan time or a discount ([`Redemption::promo`]). The answer reads
//! leniently: a field that is missing or has the wrong type reads as absent.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::billing::money;
use crate::lenient::{lenient, optional_object};

/// `POST` `{ "code" }`: redeem a partner or promo code ([`Redemption`]). Any signed-in person.
pub const REDEEM: &str = "/v1/partner-codes/redeem";

/// The body of [`REDEEM`]: the code as typed, without the spaces around it.
pub fn redeem_body(code: &str) -> Value {
    json!({ "code": code.trim() })
}

/// Read an answer into its shape. An answer that is not an object reads as the empty shape.
pub fn read(answer: &Value) -> Redemption {
    crate::lenient::read(answer)
}

/// `POST /v1/partner-codes/redeem`: a partner code's company, or a promo code's grant.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Redemption {
    #[serde(default, deserialize_with = "optional_object")]
    pub org: Option<RedeemedOrg>,
    /// The person's role in the partner code's company.
    #[serde(default, deserialize_with = "lenient")]
    pub role: Option<String>,
    /// The person made the company.
    #[serde(default, deserialize_with = "lenient")]
    pub created: bool,
    /// The person joined a company that existed.
    #[serde(default, deserialize_with = "lenient")]
    pub joined: bool,
    /// The person took a free seat.
    #[serde(default, deserialize_with = "lenient")]
    pub seat: bool,
    #[serde(default, deserialize_with = "optional_object")]
    pub promo: Option<Promo>,
}

/// The company a partner code made or joined.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct RedeemedOrg {
    #[serde(default, deserialize_with = "lenient")]
    pub id: String,
    #[serde(default, deserialize_with = "lenient")]
    pub slug: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub name: String,
}

/// What a promo code gave, by `kind`: `credit`, `monthly_credit`, `plan_time`, `model_discount`, `team_discount`,
/// `cloud_hours` or `cloud_discount`. Each kind sends only its own fields.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Promo {
    #[serde(default, deserialize_with = "lenient")]
    pub label: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub kind: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub plan: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub seats: Option<u32>,
    /// When the grant ends (ISO 8601).
    #[serde(default, deserialize_with = "lenient")]
    pub ends_at: Option<String>,
    #[serde(default, deserialize_with = "money")]
    pub credit_usd: Option<String>,
    /// A monthly credit's amount each month, for `months` months.
    #[serde(default, deserialize_with = "money")]
    pub monthly_credit_usd: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub model: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub percent: Option<u32>,
    /// The most a discount gives back.
    #[serde(default, deserialize_with = "money")]
    pub cap_usd: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub percent_per_teammate: Option<u32>,
    #[serde(default, deserialize_with = "lenient")]
    pub max_percent: Option<u32>,
    #[serde(default, deserialize_with = "lenient")]
    pub months: Option<u32>,
    /// A cloud code's free cloud hours.
    #[serde(default, deserialize_with = "lenient")]
    pub hours: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_promo_code_reads_its_grant_with_money_as_a_string_or_a_number() {
        let credit = read(
            &json!({ "promo": { "tenantId": "ten_1", "label": "launch", "kind": "credit", "creditUsd": "20.000000" } }),
        );
        let promo = credit.promo.expect("promo");
        assert_eq!(promo.kind.as_deref(), Some("credit"));
        assert_eq!(promo.credit_usd.as_deref(), Some("20.000000"));
        assert!(credit.org.is_none());
        let model = read(
            &json!({ "promo": { "kind": "model_discount", "model": "claude-opus", "percent": 20, "capUsd": 50 } }),
        );
        let promo = model.promo.expect("promo");
        assert_eq!((promo.percent, promo.cap_usd.as_deref()), (Some(20), Some("50")));
    }

    #[test]
    fn a_partner_code_reads_its_company_and_a_wrong_type_reads_as_absent() {
        let answer = read(&json!({
            "org": { "id": "ten_2", "slug": "acme", "name": "Acme" },
            "role": "owner", "created": true, "joined": false, "seat": "yes"
        }));
        assert_eq!(answer.org.map(|org| org.name), Some("Acme".into()));
        assert!(answer.created);
        assert!(!answer.seat);
        assert!(answer.promo.is_none());
        assert_eq!(read(&json!("not an object")), Redemption::default());
    }

    #[test]
    fn the_body_sends_the_code_without_spaces() {
        assert_eq!(redeem_body("  SPRING-20 \n"), json!({ "code": "SPRING-20" }));
    }
}
