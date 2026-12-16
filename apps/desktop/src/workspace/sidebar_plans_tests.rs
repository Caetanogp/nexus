//! The plans view shows each connected plan's tightest limit, and never a reading's raw error.

use nexus_workbench::event::SessionAgent;
use nexus_workbench::plans::{Limit, PlanUsage};

use super::{PlansCard, plans_card};

const NOW: i64 = 1_800_000_000_000;
const HOUR: i64 = 3_600_000;

fn limit(label: &str, used_percent: f64, resets_in_hours: i64) -> Limit {
    Limit {
        models: vec![],
        label: label.into(),
        used_percent,
        resets_at: Some(NOW + resets_in_hours * HOUR),
    }
}

fn plan(agent: SessionAgent, name: &str, limits: Vec<Limit>) -> PlanUsage {
    PlanUsage {
        plan: Some(name.into()),
        signed_in: true,
        limits,
        ..PlanUsage::signed_out(agent, None)
    }
}

#[test]
fn each_connected_plan_shows_its_tightest_limit() {
    let plans = [
        plan(
            SessionAgent::Claude,
            "Claude Max",
            vec![limit("Session", 38., 2), limit("Weekly", 61.4, 72)],
        ),
        PlanUsage::signed_out(SessionAgent::Codex, None),
    ];
    let PlansCard::Lines(lines) = plans_card(Some(Ok(&plans)), NOW) else {
        panic!("a connected plan shows a line");
    };
    assert_eq!(lines.len(), 1, "a signed-out plan shows no line");
    assert_eq!(lines[0].name, "Claude Max");
    assert_eq!(lines[0].used, Some(61));
    assert_eq!(lines[0].caption, "Weekly limit · resets in 3 d");
    assert!(!lines[0].low);
}

#[test]
fn a_plan_that_failed_to_read_says_so_quietly() {
    let mut failed = plan(SessionAgent::Claude, "Claude Max", vec![limit("Session", 99., 1)]);
    failed.error = Some("Unknown command wb_plans".into());
    let card = plans_card(Some(Ok(std::slice::from_ref(&failed))), NOW);
    assert!(!format!("{card:?}").contains("wb_plans"), "{card:?}");
    let PlansCard::Lines(lines) = card else {
        panic!("the plan keeps its line");
    };
    assert_eq!(lines[0].used, None);
}
