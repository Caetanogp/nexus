use serde_json::{Value, json};

use super::*;
use crate::error::core_error;

fn dry_run(seats: Value) -> Value {
    json!({
        "dryRun": true, "role": "member", "toSend": 2,
        "results": [
            { "email": "ana@acme.com", "status": "would_invite" },
            { "email": "bo@acme.com", "status": "already_member" },
            { "email": "cy@acme.com", "status": "would_invite" }
        ],
        "seats": seats
    })
}

fn full() -> Value {
    json!({
        "limit": 5, "free": 1, "pending": 1, "available": 0, "needed": 2, "canBuy": true,
        "perSeatUsd": "5.00", "amountDueUsd": "6.42", "interval": "month"
    })
}

#[test]
fn reads_the_dry_runs_seats() {
    let seats = dry_run_seats(&dry_run(full())).expect("seats");
    assert_eq!(
        seats,
        InviteSeats {
            limit: Some(5),
            free: 1,
            pending: 1,
            available: 0,
            needed: 2,
            can_buy: true,
            per_seat_usd: Some("5.00".into()),
            amount_due_usd: Some("6.42".into()),
            interval: Some("month".into()),
        }
    );
    // No limit, or an older Gateway: no seats.
    assert_eq!(dry_run_seats(&json!({ "toSend": 1 })), None);
    assert_eq!(dry_run_seats(&json!({ "seats": null })), None);
    assert_eq!(would_invite(&dry_run(full())), ["ana@acme.com", "cy@acme.com"]);
    assert_eq!(seats_added(&json!({ "seatsAdded": 2 })), 2);
    assert_eq!(seats_added(&json!({})), 0);
}

#[test]
fn picks_the_step_by_who_asks() {
    let need = dry_run_seats(&dry_run(full())).expect("seats");
    assert_eq!(step(Some(&need), true, false), Step::Buy(need.clone()));
    assert_eq!(step(Some(&need), false, false), Step::Blocked(ASK_OWNER));
    assert_eq!(step(Some(&need), false, true), Step::Blocked(CONTACT_US));
    let stuck = InviteSeats {
        can_buy: false,
        ..need.clone()
    };
    assert_eq!(step(Some(&stuck), true, true), Step::Blocked(CONTACT_US));
    assert_eq!(step(Some(&stuck), true, false), Step::Blocked(CHECK_BILLING));
    assert_eq!(step(Some(&stuck), false, false), Step::Blocked(ASK_OWNER));
    let enough = InviteSeats {
        needed: 0,
        ..need.clone()
    };
    assert_eq!(step(Some(&enough), false, false), Step::Send);
    assert_eq!(step(None, false, false), Step::Send);
}

#[test]
fn words_the_buy_dialog_from_the_numbers() {
    let need = dry_run_seats(&dry_run(full())).expect("seats");
    assert_eq!(buy_title(1), "Add a seat to invite");
    assert_eq!(buy_title(2), "Add 2 seats to invite");
    assert_eq!(buy_action(1), "Add seat and invite");
    assert_eq!(buy_action(3), "Add 3 seats and invite");
    assert_eq!(who(&["ana@acme.com".into()]), "ana@acme.com");
    assert_eq!(who(&["a@x.co".into(), "b@x.co".into()]), "2 people");
    assert_eq!(
        buy_body("2 people", &need),
        "Inviting 2 people needs 2 more seats. Each seat is $5 a month. You pay $6.42 today, prorated."
    );
    let one = InviteSeats {
        needed: 1,
        per_seat_usd: Some("4.5".into()),
        amount_due_usd: Some("3.2".into()),
        interval: Some("year".into()),
        ..need.clone()
    };
    assert_eq!(
        buy_body("ana@acme.com", &one),
        "Inviting ana@acme.com needs 1 more seat. Each seat is $4.50 a year. You pay $3.20 today, prorated."
    );
    assert_eq!(buy_question(&one), "Add 1 seat for $3.20 today and invite? [y/N] ");
    // A refusal's numbers carry no prices.
    let bare = InviteSeats {
        needed: 1,
        can_buy: true,
        ..InviteSeats::default()
    };
    assert_eq!(
        buy_body("ana@acme.com", &bare),
        "Inviting ana@acme.com needs 1 more seat. You pay a prorated amount today."
    );
    assert_eq!(buy_question(&bare), "Add 1 seat and invite? [y/N] ");
}

#[test]
fn reads_a_refusal_for_want_of_a_seat() {
    let refused = core_error(
        409,
        &json!({ "error": { "message": "no free seat", "code": "no_free_seat",
            "nexus": { "needed": 1, "free": 0, "pending": 2, "available": 0, "canBuy": true } } }),
    );
    let seats = shortfall(&refused).expect("a shortfall");
    assert_eq!((seats.needed, seats.pending, seats.can_buy), (1, 2, true));
    assert_eq!(seats.amount_due_usd, None);
    // A refusal without numbers still needs one seat.
    let bare = core_error(
        409,
        &json!({ "error": { "message": "no free seat", "code": "no_free_seat" } }),
    );
    assert_eq!(shortfall(&bare).map(|seats| seats.needed), Some(1));
    let other = core_error(
        409,
        &json!({ "error": { "message": "changed", "code": "count_changed" } }),
    );
    assert_eq!(shortfall(&other), None);
    assert_eq!(code(&Error::from(refused)), Some(NO_FREE_SEAT));
    assert_eq!(code(&Error::Transport(crate::error::Transport::Timeout)), None);
}
