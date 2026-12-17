use core::prelude::v1::test;

use super::{Delivery, MachineMark, Spot, is_machines_own, place_unread, row_state, waiting};
use crate::cloud::{CloudProgress, CloudState, CloudStep};
use crate::code::cloud_children::tests;
use crate::code::{CodeSession, Status};
use crate::machines::CloudView;
use nexus_remote::machine::Status as Link;
use nexus_workbench::api::HostInfo;

fn machine(state: CloudState, status: Link) -> CloudView {
    CloudView {
        status,
        read: false,
        ..tests::machine("cm_1", "cs_1", state)
    }
}

fn at_step(mut machine: CloudView, step: CloudStep, error: Option<&str>) -> CloudView {
    machine.progress = Some(CloudProgress {
        machine: machine.id.clone(),
        step,
        detail: None,
        error: error.map(str::to_string),
        code: None,
        wake: false,
    });
    machine
}

fn connecting() -> Link {
    Link::Connecting { attempt: 1 }
}

fn connected() -> Link {
    Link::Connected {
        host: HostInfo {
            version: "1.0.0".into(),
            protocol: 1,
            machine: "cloud".into(),
            org: None,
            features: Vec::new(),
        },
        update: None,
    }
}

fn unreachable() -> Link {
    Link::Unreachable {
        error: "refused".into(),
        retry_in_secs: 30,
    }
}

#[test]
fn a_message_on_its_way_shows_as_work_at_every_step() {
    let asleep = machine(CloudState::Sleeping, Link::Closed);
    let steps = [
        (asleep.clone(), "Sending · Waking the machine"),
        (
            at_step(asleep, CloudStep::Start, None),
            "Sending · Waking the machine · Starting",
        ),
        (
            at_step(machine(CloudState::Ready, connecting()), CloudStep::Setup, None),
            "Sending · Starting a machine · Preparing",
        ),
        (machine(CloudState::Ready, connecting()), "Sending · Connecting"),
        (machine(CloudState::Ready, unreachable()), "Sending · Connecting"),
        (machine(CloudState::Ready, connected()), "Sending"),
    ];
    for (machine, label) in steps {
        let state = row_state(Some(&machine), &Delivery::Sending, Status::Idle, 0);
        assert_eq!(
            (state.mark, state.machine, state.label.as_deref()),
            (Status::Running, None, Some(label))
        );
    }
}

#[test]
fn a_new_session_works_until_it_is_listed_and_says_the_long_step() {
    // Gateway has not made its machine yet.
    let state = row_state(None, &Delivery::Starting, Status::Idle, 0);
    assert_eq!(
        (state.mark, state.label.as_deref()),
        (Status::Running, Some("Starting a machine"))
    );
    let creating = machine(CloudState::Creating, Link::Closed);
    let state = row_state(Some(&creating), &Delivery::Starting, Status::Idle, 0);
    assert_eq!(state.mark, Status::Running);
    let running = machine(CloudState::Ready, connected());
    let state = row_state(Some(&running), &Delivery::Starting, Status::Idle, 0);
    assert_eq!(
        (state.mark, state.label.as_deref(), state.detail.as_deref()),
        (
            Status::Running,
            Some("Starting the session"),
            Some("This can take a few minutes.")
        )
    );
}

#[test]
fn a_failure_shows_over_a_message_on_its_way() {
    let failed = at_step(
        machine(CloudState::Sleeping, Link::Closed),
        CloudStep::Start,
        Some("no room"),
    );
    for delivery in [Delivery::None, Delivery::Sending, Delivery::Starting] {
        let state = row_state(Some(&failed), &delivery, Status::Idle, 0);
        assert_eq!(
            (state.mark, state.machine, state.detail.as_deref()),
            (Status::Failed, None, Some("no room"))
        );
    }
    let start = Delivery::StartFailed("It did not start.".into());
    for machine in [None, Some(&machine(CloudState::Ready, connected()))] {
        let state = row_state(machine, &start, Status::Idle, 0);
        assert_eq!(
            (state.mark, state.detail.as_deref()),
            (Status::Failed, Some("It did not start."))
        );
    }
}

/// A deleted machine never connects: a message or a start on its way to it has failed, not "Connecting".
#[test]
fn a_message_to_a_deleted_machine_shows_as_failed_not_connecting() {
    let gone = machine(CloudState::Gone, Link::Closed);
    for delivery in [Delivery::Sending, Delivery::Starting] {
        let state = row_state(Some(&gone), &delivery, Status::Idle, 0);
        assert_eq!(
            (state.mark, state.label.as_deref()),
            (Status::Failed, Some("Failed")),
            "{delivery:?}"
        );
    }
    // With nothing on its way, the row keeps its quiet "Deleted".
    let state = row_state(Some(&gone), &Delivery::None, Status::Idle, 0);
    assert_eq!((state.mark, state.label.as_deref()), (Status::Idle, Some("Deleted")));
}

#[test]
fn with_nothing_sent_the_row_says_what_the_machine_is() {
    let of = |machine: CloudView| {
        let state = row_state(Some(&machine), &Delivery::None, Status::Idle, 0);
        (state.mark, state.machine)
    };
    assert_eq!(
        of(machine(CloudState::Sleeping, Link::Closed)),
        (Status::Idle, Some(MachineMark::Asleep))
    );
    for lost in [Link::Closed, unreachable()] {
        assert_eq!(
            of(machine(CloudState::Ready, lost)),
            (Status::Idle, Some(MachineMark::Offline))
        );
    }
    // It may be idle or at work there: the row does not claim either.
    assert_eq!(of(machine(CloudState::Ready, connecting())), (Status::Idle, None));
    assert_eq!(of(machine(CloudState::Ready, connected())), (Status::Idle, None));
    // Typing woke it.
    let waking = at_step(machine(CloudState::Sleeping, Link::Closed), CloudStep::Start, None);
    assert_eq!(of(waking), (Status::Running, None));
    assert_eq!(of(machine(CloudState::Starting, Link::Closed)), (Status::Running, None));
}

#[test]
fn a_listed_session_keeps_its_own_mark_and_needing_the_person_wins() {
    let awake = machine(CloudState::Ready, connected());
    let state = |delivery, own| row_state(Some(&awake), &delivery, own, 0);
    for own in [Status::Running, Status::Failed, Status::Background, Status::Idle] {
        let state = state(Delivery::None, own);
        assert_eq!((state.mark, state.label), (own, None), "as a session on this computer");
    }
    assert_eq!(state(Delivery::Sending, Status::Idle).mark, Status::Running);
    assert_eq!(state(Delivery::Sending, Status::NeedsYou).mark, Status::NeedsYou);
}

#[test]
fn the_row_stood_for_the_session_its_start_learned_or_the_only_one() {
    let (lead, child) = (
        tests::session("t_1", "p", None),
        tests::session("t_2", "p", Some("t_1")),
    );
    let other = tests::session("t_3", "p", None);
    assert!(is_machines_own(None, &lead, [&lead, &child]));
    assert!(!is_machines_own(None, &child, [&lead, &child]));
    assert!(
        !is_machines_own(None, &lead, [&lead, &other]),
        "two could be it: neither is"
    );
    assert!(is_machines_own(Some("t_3"), &other, [&lead, &other]));
    assert!(!is_machines_own(Some("t_3"), &lead, [&lead, &other]));
}

#[test]
fn a_grey_row_never_stands_beside_a_known_row_or_for_it() {
    let unnamed = |status| machine(CloudState::Ready, status);
    let named = |status| {
        let mut machine = unnamed(status);
        machine.info.title = Some("Fix login redirect".into());
        machine
    };
    // A name is enough for a row, whatever its machine does.
    let all = [named(connecting()), named(unreachable()), named(Link::Closed)];
    let shown = waiting(&all, false);
    assert_eq!((shown.rows.len(), shown.skeleton, shown.failed.len()), (3, false, 0));
    // Nothing known: one grey row for all of them. A host that updates is loading, not lost.
    let none = [unnamed(connecting()), unnamed(Link::Updating)];
    let shown = waiting(&none, false);
    assert_eq!((shown.rows.len(), shown.skeleton, shown.failed.len()), (0, true, 0));
    // Beside a known row, they take rows of their own.
    assert_eq!(waiting(&none, true).rows, [0, 1]);
    let mixed = [unnamed(connecting()), named(connecting())];
    let shown = waiting(&mixed, false);
    assert_eq!((shown.rows, shown.skeleton), (vec![0, 1], false));
    // With no name and a link that gave up, one line with Retry.
    let gave_up = Link::Unreachable {
        error: "refused".into(),
        retry_in_secs: 0,
    };
    let lost = [unnamed(gave_up), unnamed(Link::Closed)];
    let shown = waiting(&lost, true);
    assert_eq!((shown.failed, shown.rows.len()), (vec![0, 1], 0));
    // A link that tries again on its own, or a machine still coming up, is loading: no "Couldn't load".
    let loading = [
        unnamed(unreachable()),
        machine(CloudState::Starting, Link::Closed),
        machine(CloudState::Queued, Link::Closed),
    ];
    let shown = waiting(&loading, false);
    assert_eq!((shown.failed.len(), shown.skeleton), (0, true));
}

#[test]
fn an_unread_session_takes_the_place_it_keeps_once_read() {
    let session = |id: &str| tests::session(id, "p", None);
    let (a, c, here) = (session("a"), session("c"), session("here"));
    let (new, b, lost) = (session("new"), session("b"), session("lost"));
    // Gateway lists a, b, c; "here" runs on this computer.
    let rank = |session: &CodeSession| ["a", "b", "c"].iter().position(|id| *id == session.id);
    let placed = place_unread(
        vec![&a, &here, &c],
        [(&lost, Spot::End), (&b, Spot::Ranked(1)), (&new, Spot::Top)],
        rank,
    );
    let ids: Vec<&str> = placed.iter().map(|session| session.id.as_str()).collect();
    assert_eq!(ids, ["new", "a", "here", "b", "c", "lost"]);
}
