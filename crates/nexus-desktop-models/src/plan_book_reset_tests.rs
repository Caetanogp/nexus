use std::time::{Duration, Instant};

use super::{begin_reset, checked, current, forget_before, reported, tests::plan, with};
use nexus_workbench::event::SessionAgent;
use nexus_workbench::plan_book::{PlanReport, ResetBoundary};
use nexus_workbench::plans::{Limit, PlanUsage};

#[test]
fn a_reset_recovers_a_lower_undated_reading_and_a_later_session_limit() {
    let agent = SessionAgent::Codex;
    let mut own = PlanUsage {
        agent,
        ..plan(None, 100.)
    };
    own.limits[0].resets_at = Some(nexus_workbench::now_ms() + 3_600_000);
    let other = PlanUsage {
        agent,
        ..plan(Some("a_2"), 44.)
    };
    let earlier = Instant::now() - Duration::from_millis(1);
    with(|book| book.learn_at(&[own.clone(), other.clone()], earlier));

    let boundary = ResetBoundary::capture();
    begin_reset(agent, &None, boundary);
    own.limits[0].used_percent = 5.;
    let later = Instant::now() + Duration::from_millis(1);
    with(|book| book.learn_at(std::slice::from_ref(&own), later));
    reported(&PlanReport {
        agent,
        account: None,
        limits: vec![Limit {
            label: "Weekly".into(),
            models: Vec::new(),
            used_percent: 20.,
            resets_at: None,
        }],
        at: nexus_workbench::now_ms() + 1,
        snapshot: None,
    });
    assert_eq!(
        current(agent, &None).expect("login before reset").limits[0].used_percent,
        100.
    );

    forget_before(agent, &None, boundary);
    let shown = current(agent, &None).expect("login after reset");
    assert_eq!(
        shown.limits.iter().map(|limit| limit.used_percent).collect::<Vec<_>>(),
        [5., 20.]
    );
    assert_eq!(current(agent, &other.account), Some(other));
}

#[test]
fn a_check_started_before_reset_cannot_restore_the_old_login_after_success() {
    let agent = SessionAgent::Codex;
    let mut own = PlanUsage {
        agent,
        ..plan(None, 100.)
    };
    own.limits[0].resets_at = Some(nexus_workbench::now_ms() + 3_600_000);
    let extra = PlanUsage {
        agent,
        ..plan(Some("a_2"), 42.)
    };
    let started = Instant::now() - Duration::from_millis(1);
    with(|book| book.learn_at(std::slice::from_ref(&own), started));

    let boundary = ResetBoundary::capture();
    begin_reset(agent, &None, boundary);
    forget_before(agent, &None, boundary);
    let finished = [own.clone(), extra.clone()];
    let shown = checked(&finished, finished.to_vec(), started);
    assert!(shown[0].limits.is_empty());
    assert!(current(agent, &None).is_none());
    assert_eq!(shown[1], extra);
    assert_eq!(current(agent, &extra.account), Some(extra));

    let later = Instant::now() + Duration::from_millis(1);
    own.limits[0].used_percent = 5.;
    let shown = checked(std::slice::from_ref(&own), vec![own.clone()], later);
    assert_eq!(shown, [own.clone()]);
    assert_eq!(current(agent, &None), Some(own.clone()));

    let mut late_old = own.clone();
    late_old.limits[0].used_percent = 100.;
    let shown = checked(std::slice::from_ref(&late_old), vec![late_old.clone()], started);
    assert_eq!(shown, [own]);
}
