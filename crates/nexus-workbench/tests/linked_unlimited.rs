//! Subsessions under the loop guard alone, as Nexus runs them (#1516), through the public workbench with the stand-in
//! `claude`.

mod support;

use nexus_workbench::event::{SessionAgent, StoredEvent, WbEvent};
use support::*;

fn started(events: &[StoredEvent]) -> bool {
    events.iter().any(|e| matches!(e.event, WbEvent::TurnStart { .. }))
}

/// Under the loop guard alone, a tree goes past every number the old limits held: more than one level deep, more
/// than four children at work, more than eight starts, and automatic turns past twelve. Nothing refuses and nothing
/// pauses.
#[tokio::test]
async fn under_the_loop_guard_nothing_else_refuses_or_pauses() {
    let s = setup("unlimited", bounded());
    let lead = root_at_work(&s, new_root(&s.project, "relay Plan the release")).await;
    // Five children that hold their turn: all at work at once.
    let mut holding = Vec::new();
    for n in 0..5 {
        let title = format!("Holder {n}");
        holding.push(start(&s, &lead.id, SessionAgent::Claude, &title, "slow Hold on").await);
    }
    for child in &holding {
        wait_for(&s.workbench, &child.id, started).await;
    }
    // Four more: nine starts in the tree.
    let mut quick = Vec::new();
    for n in 0..4 {
        let title = format!("Builder {n}");
        quick.push(start(&s, &lead.id, SessionAgent::Claude, &title, "Build it").await);
    }
    let first = thread(&s.workbench, &holding[0].id);
    assert_eq!(first.depth, 1);
    assert!(
        first.orchestration && !first.at_depth_limit,
        "a subsession may start its own"
    );
    let grandchild = start(&s, &first.id, SessionAgent::Claude, "Helper", "Help").await;
    assert_eq!(thread(&s.workbench, &grandchild.id).depth, 2);
    let listed = s.workbench.list_children(&lead.id).unwrap_or_else(|e| panic!("{e}"));
    assert!(listed.limits.live >= 5, "{:?}", listed.limits);
    // Thirteen automatic turns: one past the twelve the default used to allow.
    let c = &quick[0];
    wait_for(&s.workbench, &c.id, |e| turn_ends(e).len() == 1).await;
    for round in 0..13 {
        s.workbench
            .message_child(&lead.id, &c.id, "Again")
            .await
            .unwrap_or_else(|e| panic!("turn {round}: {e}"));
        wait_for(&s.workbench, &c.id, |e| turn_ends(e).len() == round + 2).await;
    }
    for child in &holding {
        s.workbench
            .stop_child(&lead.id, &child.id)
            .unwrap_or_else(|e| panic!("{e}"));
    }
    assert!(!thread(&s.workbench, &lead.id).crew_paused);
    end_relay(&s, &lead.id).await;
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}
