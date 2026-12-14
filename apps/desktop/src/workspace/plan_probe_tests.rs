use core::prelude::v1::test;

use nexus_workbench::{event::SessionAgent, plans::PlanUsage};

use super::plan_probe::PlanProbe;

fn plan() -> PlanUsage {
    PlanUsage::signed_out(SessionAgent::Claude, None)
}

#[test]
fn another_host_drops_the_reading_and_keeps_what_the_book_showed() {
    let mut probe = PlanProbe::default();
    probe.see_book(3, |plans| plans.to_vec());
    probe.set_reading(Some(Ok(vec![plan()])));
    probe.follow(&None);
    assert_eq!(
        probe.plans().map(<[_]>::len),
        Some(1),
        "the same host keeps its reading"
    );
    probe.follow(&Some("server".into()));
    assert!(probe.reading().is_none());
    assert!(
        !probe.stale(3),
        "no reading is never stale, and the book's changes stay seen"
    );
}

#[test]
fn plans_go_stale_when_the_book_learns_something() {
    let mut probe = PlanProbe::default();
    probe.see_book(1, |plans| plans.to_vec());
    assert!(!probe.stale(2), "nothing read yet");
    probe.set_reading(Some(Ok(vec![plan()])));
    assert!(!probe.stale(1));
    assert!(probe.stale(2));
}

#[test]
fn only_this_computers_plans_show_the_books_news() {
    let mut local = PlanProbe::default();
    local.set_reading(Some(Ok(vec![plan()])));
    local.see_book(1, |_| Vec::new());
    assert_eq!(local.plans().map(<[_]>::len), Some(0));

    let mut server = PlanProbe::default();
    server.follow(&Some("server".into()));
    server.set_reading(Some(Ok(vec![plan()])));
    server.see_book(1, |_| Vec::new());
    assert_eq!(server.plans().map(<[_]>::len), Some(1));
}
