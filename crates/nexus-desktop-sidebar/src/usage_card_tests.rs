//! The card's default view follows the plans the person connected and the sessions they ran on them.

use nexus_workbench::event::SessionAgent;
use nexus_workbench::plans::PlanUsage;

use super::{CardView, RECENT, default_view};

fn signed_in(agent: SessionAgent) -> PlanUsage {
    PlanUsage {
        signed_in: true,
        ..PlanUsage::signed_out(agent, None)
    }
}

#[test]
fn plans_show_when_most_recent_sessions_run_on_a_connected_plan() {
    let plans = [signed_in(SessionAgent::Claude)];
    let recent = [
        (SessionAgent::Claude, true),
        (SessionAgent::Claude, true),
        (SessionAgent::Codex, false),
    ];
    assert_eq!(default_view(Some(&plans), recent), CardView::Plans);
}

#[test]
fn nexus_shows_when_the_plan_the_sessions_ran_on_is_not_connected() {
    let plans = [
        signed_in(SessionAgent::Codex),
        PlanUsage::signed_out(SessionAgent::Claude, None),
    ];
    let recent = [(SessionAgent::Claude, true), (SessionAgent::Claude, true)];
    assert_eq!(default_view(Some(&plans), recent), CardView::Nexus);
}

#[test]
fn nexus_shows_when_most_recent_sessions_run_on_nexus() {
    let plans = [signed_in(SessionAgent::Claude)];
    let recent = [
        (SessionAgent::Claude, false),
        (SessionAgent::Claude, true),
        (SessionAgent::Claude, false),
    ];
    assert_eq!(default_view(Some(&plans), recent), CardView::Nexus);
}

#[test]
fn older_sessions_past_the_recent_ones_do_not_count() {
    let plans = [signed_in(SessionAgent::Claude)];
    let recent = std::iter::repeat_n((SessionAgent::Claude, false), RECENT)
        .chain(std::iter::repeat_n((SessionAgent::Claude, true), RECENT * 2));
    assert_eq!(default_view(Some(&plans), recent), CardView::Nexus);
}

#[test]
fn before_plans_are_read_the_sessions_decide() {
    assert_eq!(default_view(None, [(SessionAgent::Claude, true)]), CardView::Plans);
    assert_eq!(default_view(None, []), CardView::Nexus);
}
