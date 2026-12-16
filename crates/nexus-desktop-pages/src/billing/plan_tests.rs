//! The plan cards, the seats and the free period: what each shows and sends, from answers written as Gateway sends them.

use super::*;
// The glob import of gpui_kit brings its own `test` macro: name the built-in one.
use core::prelude::v1::test;
use free_period::{Stage, Tone};
use nexus_client::billing as wire;
use plans::{CardAction, Catalogue, Interval, PlanChoice};

fn catalogue() -> Catalogue {
    Catalogue::read(&wire::read(&json!({ "audience": "company", "plans": [
        { "plan": "teams_plus", "name": "Nexus Teams Plus", "perSeat": true, "minSeats": 3, "includedHours": 40,
          "intervals": [
            { "interval": "month", "amountUsd": "25.00", "includedUsd": "20.000000" },
            { "interval": "year", "amountUsd": "240.00", "includedUsd": "20.000000" } ] },
        { "plan": "teams_pro", "name": "Nexus Teams Pro", "perSeat": true, "minSeats": 3, "includedHours": 100,
          "intervals": [ { "interval": "month", "amountUsd": "60.00", "includedUsd": "50.000000" } ] },
        { "plan": "team", "name": "Team (legacy)", "perSeat": true, "minSeats": 2,
          "intervals": [ { "interval": "month", "amountUsd": "30.00", "includedUsd": "0" } ] }
    ]})))
}

fn live(plan: Value) -> plans::LivePlan {
    plans::parse_plan(&plan).expect("a live plan")
}

fn teams_plus_monthly(seats: u32) -> Value {
    json!({ "plan": "teams_plus", "interval": "month", "status": "active", "seats": seats,
        "currentPeriodEnd": "2027-01-01T00:00:00Z", "cancelAtPeriodEnd": false, "cancelAt": null,
        "includedUsd": "200.000000", "pendingChange": null })
}

#[test]
fn the_cards_show_pricing_v3_plans_with_their_prices() {
    let catalogue = catalogue();
    let cards = catalogue.cards();
    assert_eq!(
        cards.iter().map(|plan| plan.key.as_str()).collect::<Vec<_>>(),
        ["teams_plus", "teams_pro"]
    );
    assert!(catalogue.company && catalogue.offers_intervals());
    // $240 a year against $300 for twelve months.
    assert_eq!(catalogue.yearly_saving(), 20);
    let plus = cards[0];
    assert_eq!(plans::plan_label(&plus.name), "Teams Plus");
    let month = plans::card_price(plus, Interval::Month).unwrap();
    assert_eq!(
        plans::price_line(plus, &month).as_deref(),
        Some("$25 per seat per month")
    );
    assert_eq!(plans::price_note(&month), None);
    assert_eq!(
        plans::included_line(plus, &month),
        "Includes 40 cloud hours and $20 of AI per seat each month"
    );
    let year = plans::card_price(plus, Interval::Year).unwrap();
    assert_eq!(plans::price_note(&year).as_deref(), Some("$20 a month, billed yearly"));
    // Teams Pro sells monthly only, whichever interval is picked.
    let pro = plans::card_price(cards[1], Interval::Year).unwrap();
    assert!(pro.only && pro.interval == Interval::Month);
    assert_eq!(plans::price_note(&pro).as_deref(), Some("Billed monthly only"));
}

#[test]
fn a_card_subscribes_without_a_plan_and_switches_with_one() {
    let catalogue = catalogue();
    let cards = catalogue.cards();
    let (plus, pro) = (cards[0], cards[1]);
    assert_eq!(
        plans::card_action(plus, Interval::Month, None),
        (false, CardAction::Subscribe)
    );
    // Without a plan, a per-seat plan starts at its minimum.
    let choice = PlanChoice::of(plus, Interval::Month, None);
    assert_eq!(
        choice.body(None),
        json!({ "plan": "teams_plus", "interval": "month", "seats": 3 })
    );

    let held = live(teams_plus_monthly(10));
    assert_eq!(
        plans::card_action(plus, Interval::Month, Some(&held)),
        (true, CardAction::Here)
    );
    assert_eq!(
        plans::card_action(plus, Interval::Year, Some(&held)),
        (false, CardAction::Switch("Switch to yearly".into()))
    );
    assert_eq!(
        plans::card_action(pro, Interval::Month, Some(&held)),
        (false, CardAction::Switch("Switch to Teams Pro".into()))
    );
    // A switch keeps the seats bought, and asks for a dry run first.
    let upgrade = PlanChoice::of(pro, Interval::Month, Some(&held));
    assert_eq!(
        upgrade.body(Some(true)),
        json!({ "plan": "teams_pro", "interval": "month", "seats": 10, "dryRun": true })
    );
    assert_eq!(
        plans::card_seats_line(plus, Some(&held)),
        "10 purchased seats. Assign seats to members under Seats."
    );
    assert_eq!(
        plans::card_seats_line(pro, Some(&held)),
        "Starts with 3 seats. Assign seats to members under Seats."
    );
}

#[test]
fn a_switch_says_what_it_charges_and_when() {
    let now: wire::PlanChange = wire::read(
        &json!({ "when": "now", "at": "2026-12-07T10:00:00Z", "amountDueUsd": "41.935483", "dryRun": true }),
    );
    assert_eq!(
        plans::change_preview(&now),
        "$41.93 today, prorated. The included usage grows at once."
    );
    let later: wire::PlanChange =
        wire::read(&json!({ "when": "period_end", "at": "2027-01-01T00:00:00Z", "amountDueUsd": "0", "dryRun": true }));
    assert_eq!(
        plans::change_preview(&later),
        "Starts on 1 Jan 2027, when the period ends. Nothing is charged now."
    );
    let choice = PlanChoice {
        plan: "teams_pro".into(),
        interval: Interval::Month,
        seats: Some(10),
    };
    assert_eq!(plans_view::plan_changed_note(&choice, &now), "You're on Teams Pro now.");
    assert_eq!(
        plans_view::plan_changed_note(&choice, &later),
        "You move to Teams Pro on 1 Jan 2027."
    );
}

#[test]
fn billing_reads_the_plan_the_free_period_and_the_backup_card() {
    let mut answer = json!({
        "mode": "live",
        "plan": teams_plus_monthly(10),
        "defaultPaymentMethod": { "type": "card", "brand": "visa", "last4": "4242", "expMonth": 4, "expYear": 2030 },
        "additionalPaymentMethod": null,
        "trial": null
    });
    let billing = parse_billing(&answer).unwrap();
    assert_eq!(plans::plan_key(billing.plan.as_ref()), "teams_plus:month:10:active");
    assert_eq!(billing.additional, Some(None));
    assert!(billing.trial.is_none() && !billing.plan_locked);

    answer["plan"]["cancelAtPeriodEnd"] = json!(true);
    answer["plan"]["pendingChange"] =
        json!({ "plan": "teams_plus", "interval": "month", "seats": 8, "at": "2027-01-01T00:00:00Z" });
    answer["additionalPaymentMethod"] = json!({ "type": "card", "brand": "mastercard", "last4": "4444" });
    answer["planSettlementPending"] = json!(true);
    let billing = parse_billing(&answer).unwrap();
    let plan = billing.plan.as_ref().unwrap();
    assert_eq!(plan.ends.as_deref(), Some("2027-01-01T00:00:00Z"));
    assert_eq!(plan.pending.as_ref().map(|pending| pending.seats), Some(8));
    assert_eq!(
        billing
            .additional
            .clone()
            .flatten()
            .map(|method| method.short())
            .as_deref(),
        Some("Mastercard ·· 4444")
    );
    assert!(billing.plan_locked);
    assert_eq!(watched_key(WaitKind::Backup, &billing), "card:mastercard::4444");

    // A subscription that is over holds no plan; an older Gateway sends no backup card at all.
    answer["plan"]["status"] = json!("canceled");
    answer.as_object_mut().unwrap().remove("additionalPaymentMethod");
    let billing = parse_billing(&answer).unwrap();
    assert!(billing.plan.is_none() && billing.additional.is_none());
    assert_eq!(watched_key(WaitKind::Plan, &billing), "none");
}

#[test]
fn me_reads_who_gives_seats() {
    let admin =
        parse_me(&json!({ "tenant": { "name": "Acme" }, "user": { "id": "u_2" }, "role": "admin", "permissions": [] }));
    assert!(admin.assigns_seats && !admin.owner);
    assert_eq!(admin.user_id, "u_2");
    let member = parse_me(&json!({ "role": "member", "permissions": [] }));
    assert!(!member.assigns_seats && member.user_id.is_empty());
}

fn seats_answer() -> wire::Seats {
    wire::read(
        &json!({ "limit": 10, "source": "stripe", "assigned": 8, "free": 2, "members": [
            { "userId": "u1", "email": "zoe@acme.test", "name": "Zoe", "holdsSeat": true },
            { "userId": "u2", "email": "bo@acme.test", "name": "", "holdsSeat": false },
            { "userId": "u3", "email": "al@acme.test", "name": "Al", "holdsSeat": true }
        ]}),
    )
}

#[test]
fn seats_say_how_many_are_used_and_who_waits() {
    let mut answer = seats_answer();
    assert_eq!(
        seats::summary(&answer),
        ("Seats: 8 of 10 in use".into(), Some("2 free".into()))
    );
    assert!(!seats::full(&answer));
    let order: Vec<String> = seats::order(&answer.members)
        .iter()
        .map(|member| seats::who(member).to_string())
        .collect();
    assert_eq!(order, ["bo@acme.test", "Al", "Zoe"]);
    answer.free = Some(0);
    assert_eq!(seats::summary(&answer).1.as_deref(), Some("none free"));
    assert!(seats::full(&answer));
    assert_eq!(
        seats::self_text(false),
        "You don't have a seat. An owner or admin can give you one."
    );
}

#[test]
fn the_seat_stepper_prices_and_bounds_the_change() {
    let catalogue = catalogue();
    let held = live(teams_plus_monthly(10));
    let price = seats::seat_price(Some(&held), Some(&catalogue));
    assert_eq!(price, Some(("25.00".into(), Interval::Month)));
    assert_eq!(
        seats::plan_seat_line("teams_plus", price.as_ref(), 10),
        "Teams Plus · $25 a seat each month · $250 a month"
    );

    // An older Gateway sends no cap: up to 1,000, with nothing said at the top.
    let bounds = seats::bounds(8, 3, 10, seats::Cap::Unknown);
    assert_eq!((bounds.min, bounds.max), (8, 1000));
    assert_eq!(bounds.why(8).as_deref(), Some("Remove seats from members first."));
    assert_eq!(bounds.why(9), None);
    assert_eq!(bounds.clamp(2), 8);
    assert_eq!(bounds.clamp(5000), 1000);
    assert_eq!(bounds.why_not_more(1000), None);
    assert_eq!(
        seats::bounds(1, 3, 3, seats::Cap::Unknown).why(3).as_deref(),
        Some("Your plan needs at least 3 seats.")
    );
    assert_eq!(
        seats::problem(Some("too_many_seats")),
        Some("Invite people to add seats.")
    );
}

#[test]
fn the_seat_stepper_stops_at_gateways_cap() {
    let mut answer = seats_answer();
    assert_eq!(seats::Cap::of(&answer), seats::Cap::Unknown);
    answer.max = Some(12);
    answer.can_buy = Some(true);
    assert_eq!(seats::Cap::of(&answer), seats::Cap::At(12));
    let bounds = seats::bounds(8, 3, 10, seats::Cap::At(12));
    assert_eq!((bounds.min, bounds.max), (8, 12));
    assert_eq!(bounds.clamp(40), 12);
    assert_eq!(bounds.why_not_more(11), None);
    assert_eq!(bounds.why_not_more(12), Some("Invite people to add seats."));
    // A plan that already holds more seats than the cap keeps them, and cannot go up.
    let over = seats::bounds(8, 3, 15, seats::Cap::At(12));
    assert_eq!(over.max, 15);
    assert_eq!(over.why_not_more(15), Some("Invite people to add seats."));
    // Seats nobody here can buy can still go down, never up, and the stepper says nothing about invitations.
    answer.can_buy = Some(false);
    answer.max = None;
    assert_eq!(seats::Cap::of(&answer), seats::Cap::NoBuying);
    let fixed = seats::bounds(8, 3, 10, seats::Cap::NoBuying);
    assert_eq!((fixed.min, fixed.max), (8, 10));
    assert_eq!(fixed.why_not_more(10), None);
}

#[test]
fn a_waiting_member_offers_add_seats_when_none_is_free() {
    assert_eq!(seats::seat_action(false, false, false), "Give seat");
    assert_eq!(seats::seat_action(false, false, true), "Add seats");
    assert_eq!(seats::seat_action(false, true, true), "Remove seat");
    assert_eq!(seats::seat_action(true, false, true), "Giving…");
}

#[test]
fn the_seat_stepper_previews_the_change() {
    let catalogue = catalogue();
    let held = live(teams_plus_monthly(10));
    let price = seats::seat_price(Some(&held), Some(&catalogue));

    // While the dry run is on its way, the head only.
    assert_eq!(seats::preview(10, 12, price.as_ref(), None), "+2 seats → $300 a month.");
    let now: wire::PlanChange =
        wire::read(&json!({ "when": "now", "at": "2026-12-07T00:00:00Z", "amountDueUsd": "6.45" }));
    assert_eq!(
        seats::preview(10, 12, price.as_ref(), Some(&now)),
        "+2 seats → $300 a month. Today you pay $6.45 for the rest of this period."
    );
    let later: wire::PlanChange =
        wire::read(&json!({ "when": "period_end", "at": "2027-03-01T00:00:00Z", "amountDueUsd": "0" }));
    assert_eq!(
        seats::preview(10, 9, price.as_ref(), Some(&later)),
        "−1 seat → $225 a month. Takes effect on 1 Mar. You keep 10 seats until then."
    );
    assert_eq!(seats::verb(10, 12), "Add 2 seats");
    assert_eq!(seats::verb(10, 9), "Remove 1 seat");
    assert_eq!(seats::changed_note(12, &now), "Your plan has 12 seats now.");
    assert_eq!(seats::changed_note(9, &later), "Your plan drops to 9 seats on 1 Mar.");
    assert_eq!(seats::problem(Some("no_free_seat")), Some("No seat is free."));
    assert_eq!(seats::problem(Some("something_new")), None);
}

fn trial(choice: Option<&str>, has_card: bool) -> free_period::Trial {
    free_period::parse_trial(&json!({
        "source": "partner_code", "plan": "teams_plus", "seats": 10,
        "startsAt": "2026-11-01T00:00:00Z", "endsAt": "2026-12-01T00:00:00Z",
        "hasCard": has_card, "choice": choice
    }))
    .expect("a free period")
}

fn at(iso: &str) -> i64 {
    iso_ms(iso).expect("a time")
}

#[test]
fn the_free_period_card_counts_the_days_left() {
    let trial = trial(None, false);
    let head = free_period::head(&trial, at("2026-11-08T12:00:00Z"));
    assert_eq!(head.title, "Teams Plus · free until 1 Dec 2026");
    assert_eq!(head.left, "23 days left");
    assert_eq!((head.from.as_str(), head.to.as_str()), ("1 Nov", "1 Dec"));
    assert!((head.elapsed - 0.25).abs() < 0.01);
    assert_eq!(free_period::head(&trial, at("2026-11-30T23:00:00Z")).left, "1 day left");
    assert!(trial.running(at("2026-11-30T23:00:00Z")));
    assert!(!trial.running(at("2026-12-01T00:00:00Z")));
    assert_eq!(free_period::seats_line(10, Some(12)), "Seats: 10 of 10 in use");
    assert_eq!(free_period::seats_line(10, None), "Seats: 10");
}

#[test]
fn the_free_period_meters_warn_without_a_card() {
    let allowance = |ai: &str, hours: f64| Allowance {
        reset_at: "2026-12-01T00:00:00Z".into(),
        ai: Some((ai.into(), "0".into())),
        cloud: Some((hours, 0.)),
        ai_included: Some("200.000000".into()),
        cloud_included: Some(400.),
    };
    let calm = free_period::meters(Some(&allowance("50.000000", 100.)));
    assert_eq!(calm[0].text, "$50 of $200 used");
    assert_eq!(calm[1].text, "100 of 400 hours");
    assert_eq!(free_period::tone(&trial(None, false), &calm), (Tone::Calm, None));

    let near = free_period::meters(Some(&allowance("170.000000", 100.)));
    assert_eq!(
        free_period::tone(&trial(None, false), &near),
        (Tone::Warn, Some("You've used 85% of what's included.".into()))
    );
    // With a card, usage past the allowance is billed, so nothing warns.
    assert_eq!(free_period::tone(&trial(None, true), &near), (Tone::Calm, None));

    let stopped = free_period::meters(Some(&allowance("50.000000", 400.)));
    assert_eq!(
        free_period::tone(&trial(None, false), &stopped),
        (
            Tone::Stopped,
            Some("Cloud usage stopped. Your own keys keep working.".into())
        )
    );
    assert_eq!(free_period::hours(212.25), "212.2");
}

#[test]
fn the_choice_after_the_free_period_opens_a_week_before_its_end() {
    let open = trial(None, false);
    assert_eq!(free_period::stage(&open, at("2026-11-20T00:00:00Z")), Stage::None);
    assert_eq!(free_period::stage(&open, at("2026-11-24T00:00:00Z")), Stage::Choose);
    assert_eq!(free_period::stage(&open, at("2026-12-02T00:00:00Z")), Stage::None);
    let chosen = trial(Some("teams_pro"), true);
    assert_eq!(
        free_period::stage(&chosen, at("2026-11-02T00:00:00Z")),
        Stage::Chosen("teams_pro".into())
    );

    let catalogue = catalogue();
    assert_eq!(
        free_period::chosen_line(&chosen, "teams_pro", Some(&catalogue)),
        "From 1 Dec: Teams Pro, $600 a month"
    );
    assert_eq!(
        free_period::chosen_line(&chosen, "free", Some(&catalogue)),
        "From 1 Dec: Free"
    );
    assert_eq!(
        free_period::no_choice_line(&open),
        "If you don't choose, you move to Free on 1 Dec."
    );

    let cards = free_period::choice_cards(&open, Some(&catalogue));
    assert_eq!(
        cards.iter().map(|card| card.action.as_str()).collect::<Vec<_>>(),
        ["Keep Teams Plus", "Move to Teams Pro", "Drop to Free"]
    );
    assert!(cards[0].current && !cards[1].current);
    assert_eq!(cards[0].price, "$25 × 10 seats = $250 a month");
    assert_eq!(cards[0].includes, "$20 AI and 40 hours per seat, pooled");
    assert_eq!(
        cards[1].summary.as_deref(),
        Some("Teams Pro · 10 seats · $600 a month · starts 1 Dec · nothing charged before")
    );
    // Free saves at once: it has no confirm.
    assert_eq!(cards[2].summary, None);
    assert_eq!(cards[2].includes, "Included AI and cloud hours end on 1 Dec.");
    // Without prices, the cards still say how it bills.
    assert_eq!(
        free_period::choice_cards(&open, None)[0].price,
        "Billed per seat each month, 10 seats"
    );
}
