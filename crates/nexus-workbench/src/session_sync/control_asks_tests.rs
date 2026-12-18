//! The per-device grant's requests, answers, grandfathering and browser lapse.

use rusqlite::params;

use super::{ASK_SHOWN_MS, BROWSER, BROWSER_IDLE_MS, DECLINE_QUIET_MS, migrate};
use crate::session_sync::{DeviceTrust, Identity};
use crate::store::Store;

const NOW: i64 = 1_000 * BROWSER_IDLE_MS;

fn me() -> Identity {
    Identity {
        scope: "gw|org".into(),
        user: "person-a".into(),
    }
}

fn asked(store: &Store, now: i64) -> Vec<String> {
    let asks = store.control_asks(&me(), now).expect("asks");
    asks.into_iter().map(|ask| ask.device_id).collect()
}

/// A request shows until the person answers it or it gets old; "Don't allow" quiets it for a day; Allow and Remove
/// end it.
#[test]
fn a_request_shows_until_the_person_answers_it() {
    let store = Store::in_memory().expect("store");
    let me = me();
    store
        .control_ask(&me, "dev_old", None, NOW - ASK_SHOWN_MS - 1)
        .expect("ask");
    store.control_ask(&me, "dev_a", None, NOW - 2).expect("ask");
    store.control_ask(&me, "dev_b", None, NOW - 1).expect("ask");
    assert_eq!(
        asked(&store, NOW),
        ["dev_b", "dev_a"],
        "newest first, an old one hidden"
    );

    store.control_decline(&me, "dev_a", NOW).expect("declined");
    store.control_ask(&me, "dev_a", None, NOW + 1).expect("asks again");
    assert_eq!(asked(&store, NOW + 1), ["dev_b"], "quiet after Don't allow");
    let later = NOW + DECLINE_QUIET_MS + 1;
    store.control_ask(&me, "dev_a", None, later).expect("asks again");
    assert_eq!(asked(&store, later), ["dev_a"], "asks again a day later");

    store.control_allow(&me, "dev_a", later).expect("allowed");
    assert!(asked(&store, later).is_empty());
    store.control_ask(&me, "dev_b", None, later).expect("ask");
    store.control_revoke(&me, "dev_b").expect("removed");
    assert!(asked(&store, later).is_empty(), "a removed device does not ask");
}

/// A device that said it is a browser stays one, and its grant lapses after a month without use.
#[test]
fn a_browser_grant_lapses_after_a_month_without_use() {
    let store = Store::in_memory().expect("store");
    let me = me();
    store.set_control_enabled(&me, true).expect("on");
    store.control_ask(&me, "dev_web", Some(BROWSER), NOW).expect("ask");
    store
        .control_ask(&me, "dev_web", None, NOW)
        .expect("asks without saying");
    store.control_allow(&me, "dev_web", NOW).expect("allowed");
    store.control_allow(&me, "dev_phone", NOW).expect("allowed");
    store.control_note_client(&me, "dev_web", None).expect("noted");
    assert_eq!(
        store.control_client(&me, "dev_web").expect("client").as_deref(),
        Some(BROWSER)
    );

    let idle = NOW + BROWSER_IDLE_MS;
    assert!(!store.control_grant_lapsed(&me, "dev_web", idle - 1).expect("fresh"));
    assert!(store.control_grant_lapsed(&me, "dev_web", idle).expect("lapsed"));
    assert!(
        !store
            .control_grant_lapsed(&me, "dev_phone", idle)
            .expect("a phone's does not")
    );
    store.control_used(&me, "dev_web", None, idle - 10).expect("used");
    assert!(!store.control_grant_lapsed(&me, "dev_web", idle).expect("used lately"));
}

/// The first start with per-device grants keeps control for the devices that used it here in the last month, unless
/// control was scoped or the device was removed. Others ask.
#[test]
fn the_devices_that_controlled_this_computer_lately_keep_control() {
    let store = Store::in_memory().expect("store");
    let me = me();
    let db = &store.db;
    db.execute_batch("drop table code_control_asks").expect("as before");
    for (device, at) in [
        ("dev_recent", NOW - 1),
        ("dev_stale", NOW - 31 * 24 * 60 * 60 * 1000),
        ("dev_gone", NOW),
    ] {
        db.execute(
            "insert into code_control_devices(scope,owner,device_id,last_used) values(?1,?2,?3,?4)",
            params![me.scope, me.user, device, at],
        )
        .expect("used");
    }
    db.execute(
        "insert into link_phones(scope,owner,device_id,last_linked) values(?1,?2,'dev_linked',?3)",
        params![me.scope, me.user, NOW],
    )
    .expect("linked");
    db.execute(
        "insert into code_control_revoked_devices(scope,owner,device_id) values(?1,?2,'dev_gone')",
        params![me.scope, me.user],
    )
    .expect("removed");
    let other = Identity {
        scope: "gw|org".into(),
        user: "person-b".into(),
    };
    db.execute(
        "insert into code_control_devices(scope,owner,device_id,last_used) values(?1,?2,'dev_scoped',?3)",
        params![other.scope, other.user, NOW],
    )
    .expect("used");
    store
        .set_granted_control(&other, DeviceTrust::Approvals, true)
        .expect("scoped");

    migrate(db, NOW).expect("migrated");
    let mut grants = store.control_grants(&me).expect("grants");
    grants.sort();
    assert_eq!(grants, ["dev_linked", "dev_recent"]);
    assert!(store.control_grants(&other).expect("grants").is_empty());
    // Once only: a later start grants nothing more.
    db.execute(
        "insert into code_control_devices(scope,owner,device_id,last_used) values(?1,?2,'dev_new',?3)",
        params![me.scope, me.user, NOW],
    )
    .expect("used");
    migrate(db, NOW).expect("again");
    assert_eq!(store.control_grants(&me).expect("grants").len(), 2);
}
