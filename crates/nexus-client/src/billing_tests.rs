use serde_json::{Value, json};

use super::*;

/// The plan catalogue's answer before Gateway sells the new price list, and after.
fn earlier_list() -> Value {
    json!({ "version": "v3", "plans": [], "legacy_names": {} })
}
fn new_list() -> Value {
    json!({
        "version": "v4",
        "plans": [],
        "legacy_names": { "plus": "Lite", "pro": "Plus", "teams_plus": "Teams Lite", "teams_pro": "Teams Plus" },
    })
}
const EARLIER_KEYS: [&str; 4] = ["plus", "pro", "teams_plus", "teams_pro"];

#[test]
fn plan_names_stay_until_gateway_sells_the_new_list() {
    let names = legacy_names(&earlier_list());
    assert!(names.is_empty());
    assert_eq!(
        EARLIER_KEYS.map(|key| plan_name(key, &names)),
        ["Plus", "Pro", "Teams Plus", "Teams Pro"]
    );
}

#[test]
fn earlier_plans_take_the_new_names_once_gateway_sells_the_new_list() {
    let names = legacy_names(&new_list());
    assert_eq!(
        EARLIER_KEYS.map(|key| plan_name(key, &names)),
        ["Lite", "Plus", "Teams Lite", "Teams Plus"]
    );
    assert_eq!(
        ["v4_lite", "v4_plus", "v4_pro", "v4_max", "v4_teams_max"].map(|key| plan_name(key, &names)),
        ["Lite", "Plus", "Pro", "Max", "Teams Max"]
    );
}

#[test]
fn an_unreadable_or_missing_catalogue_renames_nothing() {
    for answer in [
        Value::Null,
        json!({ "error": "not_found" }),
        json!({ "legacy_names": ["plus"] }),
        json!({ "legacy_names": { "plus": 1, "pro": "" } }),
    ] {
        let names = legacy_names(&answer);
        assert!(names.is_empty(), "{answer}");
        assert_eq!(plan_name("plus", &names), "Plus");
    }
    let none = BTreeMap::new();
    assert_eq!(plan_name("teams_free", &none), "Teams Free");
    assert_eq!(plan_name("max_200", &none), "Max 200");
    assert_eq!(plan_name("", &none), "");
    assert_eq!(PLANS_CATALOG, "/v1/plans/catalog");
}

#[test]
fn paths_name_each_route_once_and_encode_the_receipt() {
    assert_eq!(receipt("pi_3Abc-9.x~"), "/v1/billing/receipts/pi_3Abc-9.x~");
    assert_eq!(receipt("month:2026-10"), "/v1/billing/receipts/month%3A2026-10");
    // Stricter than `encodeURIComponent`: the page always encoded these too.
    assert_eq!(receipt("a!b*(c)'/ d"), "/v1/billing/receipts/a%21b%2A%28c%29%27%2F%20d");
}

#[test]
fn links_and_confirmations_read_leniently() {
    assert_eq!(
        read::<Link>(&json!({ "url": "https://pay" })).url.as_deref(),
        Some("https://pay")
    );
    assert_eq!(read::<Link>(&json!({ "url": 7 })).url, None);
    assert_eq!(read::<Link>(&json!(["https://pay"])).url, None);
    assert_eq!(read::<Link>(&Value::Null).url, None);

    let redirect: Confirmation = read(&json!({ "status": "redirect", "url": "https://bank" }));
    assert_eq!(
        (redirect.status.as_deref(), redirect.url.as_deref()),
        (Some("redirect"), Some("https://bank"))
    );
    let bare: Confirmation = read(&json!({ "status": "redirect", "url": null }));
    assert_eq!((bare.status.as_deref(), bare.url), (Some("redirect"), None));
}

#[test]
fn a_purchase_reads_its_amount_as_text() {
    let credited: Purchase = read(&json!({ "status": "credited", "amountUsd": "25.00" }));
    assert_eq!(credited.status.as_deref(), Some("credited"));
    assert_eq!(credited.amount_usd.as_deref(), Some("25.00"));
    assert_eq!(
        read::<Purchase>(&json!({ "amountUsd": 25 })).amount_usd.as_deref(),
        Some("25")
    );
    assert_eq!(
        read::<Purchase>(&json!({ "amountUsd": 12.5 })).amount_usd.as_deref(),
        Some("12.5")
    );
    assert_eq!(read::<Purchase>(&json!({ "amountUsd": true })).amount_usd, None);
    let checkout: Purchase = read(&json!({ "url": "" }));
    assert_eq!((checkout.status, checkout.url.as_deref()), (None, Some("")));
}

#[test]
fn plans_drop_what_does_not_read() {
    let plans: Plans = read(&json!({ "plans": [
        { "plan": "pro", "includedHours": 40 },
        { "plan": "plus", "includedHours": 1.5 },
        { "plan": 3, "includedHours": -1 },
        "teams_pro"
    ]}));
    assert_eq!(plans.plans.len(), 3);
    assert_eq!(
        (plans.plans[0].plan.as_deref(), plans.plans[0].included_hours),
        (Some("pro"), Some(40))
    );
    assert_eq!(plans.plans[1].included_hours, None);
    assert_eq!(
        (plans.plans[2].plan.as_deref(), plans.plans[2].included_hours),
        (None, None)
    );
    assert!(read::<Plans>(&json!({ "plans": "pro" })).plans.is_empty());
    assert!(read::<Plans>(&Value::Null).plans.is_empty());
}

#[test]
fn plan_and_seat_paths_name_each_route_once() {
    assert_eq!(org_seat("u_1"), "/v1/orgs/seats/u_1");
    assert_eq!(org_seat("a/b c"), "/v1/orgs/seats/a%2Fb%20c");
}

#[test]
fn the_catalogue_reads_prices_and_seats() {
    let plans: Plans = read(&json!({ "audience": "company", "plans": [{
        "plan": "teams_plus", "name": "Nexus Teams Plus", "perSeat": true, "minSeats": 3, "includedHours": 40,
        "intervals": [
            { "interval": "month", "amountUsd": "25.00", "includedUsd": "20.000000", "error": null },
            { "interval": "year", "amountUsd": null, "includedUsd": "20.000000", "error": "stripe_error" }
        ]
    }]}));
    assert_eq!(plans.audience.as_deref(), Some("company"));
    let plan = &plans.plans[0];
    assert_eq!(
        (plan.per_seat, plan.min_seats, plan.included_hours),
        (true, Some(3), Some(40))
    );
    assert_eq!(plan.intervals[0].amount_usd.as_deref(), Some("25.00"));
    assert_eq!(plan.intervals[1].amount_usd, None);
    assert_eq!(plan.intervals[1].included_usd.as_deref(), Some("20.000000"));
}

#[test]
fn a_change_seats_and_a_trial_choice_read_leniently() {
    let change: PlanChange =
        read(&json!({ "when": "now", "at": "2026-12-07T00:00:00Z", "amountDueUsd": "6.45", "dryRun": true }));
    assert_eq!(change.when.as_deref(), Some("now"));
    assert_eq!(change.amount_due_usd.as_deref(), Some("6.45"));
    assert!(!change.pending && change.url.is_none());
    let pending: PlanChange = read(&json!({ "when": "now", "amountDueUsd": null, "pending": true }));
    assert!(pending.pending && pending.amount_due_usd.is_none());

    let seats: Seats = read(
        &json!({ "limit": 10, "source": "stripe", "assigned": 8, "free": 2, "members": [
            { "userId": "u1", "email": "a@x.test", "name": "Ana", "role": "owner", "holdsSeat": true },
            { "userId": "u2", "email": "b@x.test", "name": null, "holdsSeat": false },
            7
        ]}),
    );
    assert_eq!((seats.limit, seats.assigned, seats.free), (Some(10), 8, Some(2)));
    assert_eq!(seats.members.len(), 2);
    assert_eq!(
        (seats.members[1].name.as_str(), seats.members[1].holds_seat),
        ("", false)
    );
    assert_eq!(read::<Seats>(&json!({ "limit": null })).limit, None);
    // An older Gateway sends no cap: the fields read as unknown.
    assert_eq!((seats.pending, seats.max, seats.can_buy), (None, None, None));
    let capped: Seats = read(&json!({ "limit": 10, "assigned": 8, "pending": 3, "max": 11, "canBuy": true }));
    assert_eq!(
        (capped.pending, capped.max, capped.can_buy),
        (Some(3), Some(11), Some(true))
    );
    let grant: Seats = read(&json!({ "limit": 10, "source": "grant", "max": null, "canBuy": false }));
    assert_eq!((grant.max, grant.can_buy), (None, Some(false)));

    let choice: TrialChoice = read(&json!({ "trial": {}, "checkout": { "url": "https://pay" } }));
    assert_eq!(
        choice.checkout.and_then(|link| link.url).as_deref(),
        Some("https://pay")
    );
    assert_eq!(read::<TrialChoice>(&json!({ "checkout": null })).checkout, None);
}
