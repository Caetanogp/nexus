use chrono::TimeZone as _;
use nexus_workbench::event::SessionAgent;
use nexus_workbench::plans::{Limit, PlanSource, PlanUsage};

use super::{Chip, pick_for, reset_line, rows};

fn plan(account: Option<&str>, email: &str) -> PlanUsage {
    PlanUsage {
        agent: SessionAgent::Claude,
        account: account.map(String::from),
        email: Some(email.into()),
        plan: Some("Claude Team".into()),
        signed_in: true,
        active: false,
        limits: Vec::new(),
        resets: None,
        error: None,
        no_reading: None,
        google_cloud: false,
        unavailable: false,
        source: PlanSource::Live,
        fetched_at: None,
    }
}

fn summary(rows: &[super::Row<'_>]) -> Vec<(Option<String>, bool, Option<Chip>)> {
    rows.iter()
        .map(|row| (row.plan.account.clone(), row.checked, row.chip))
        .collect()
}

#[test]
fn checks_the_account_in_use_with_no_chips() {
    let (own, extra) = (plan(None, "work@x"), plan(Some("a_1"), "me@x"));
    let shown = rows(&[&own, &extra], None, None);
    assert_eq!(summary(&shown), [(None, true, None), (Some("a_1".into()), false, None)]);
    // The account in use takes no click; another one picks it.
    assert_eq!(pick_for(&shown[0]), None);
    assert_eq!(pick_for(&shown[1]).as_deref(), Some("a_1"));
}

#[test]
fn a_waiting_pick_says_this_turn_and_next_turn_and_its_undo_picks_back() {
    let (own, extra) = (plan(None, "work@x"), plan(Some("a_1"), "me@x"));
    // The agent runs on its own login; the next turn starts on a_1.
    let shown = rows(&[&own, &extra], None, Some("a_1"));
    assert_eq!(
        summary(&shown),
        [
            (None, false, Some(Chip::ThisTurn)),
            (Some("a_1".into()), true, Some(Chip::NextTurn)),
        ]
    );
    // A click on "This turn" picks it back: `""` is the agent's own login.
    assert_eq!(pick_for(&shown[0]).as_deref(), Some(""));
    assert_eq!(pick_for(&shown[1]), None);
    // Once the next turn runs on it, the chips go.
    let moved = rows(&[&own, &extra], Some("a_1"), Some("a_1"));
    assert_eq!(summary(&moved), [(None, false, None), (Some("a_1".into()), true, None)]);
}

#[test]
fn a_third_account_stays_plain_while_a_pick_waits() {
    let (own, one, two) = (plan(None, "a@x"), plan(Some("a_1"), "b@x"), plan(Some("a_2"), "c@x"));
    let shown = rows(&[&own, &one, &two], Some("a_1"), Some("a_2"));
    assert_eq!(
        shown.iter().map(|row| row.chip).collect::<Vec<_>>(),
        [None, Some(Chip::ThisTurn), Some(Chip::NextTurn)]
    );
}

#[test]
fn says_when_each_limit_resets() {
    let zone = chrono::FixedOffset::east_opt(0).unwrap_or_else(|| panic!("zone"));
    let ms = |day: u32, hour: u32| {
        zone.with_ymd_and_hms(2026, 12, day, hour, 0, 0)
            .single()
            .map(|at| at.timestamp_millis())
            .unwrap_or_default()
    };
    let now = ms(11, 12);
    let limit = |resets_at| Limit {
        models: Vec::new(),
        label: "Session".into(),
        used_percent: 40.,
        resets_at,
    };
    assert_eq!(
        reset_line(&limit(Some(ms(11, 15))), now, &zone),
        "Resets today at 3:00 PM"
    );
    assert_eq!(
        reset_line(&limit(Some(ms(18, 13))), now, &zone),
        "Resets Dec 18 at 1:00 PM"
    );
    assert_eq!(reset_line(&limit(Some(now)), now, &zone), "Resetting now");
    assert_eq!(reset_line(&limit(None), now, &zone), "Reset not reported");
}
