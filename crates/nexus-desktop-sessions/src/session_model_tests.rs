use std::collections::HashSet;

use super::{CloudSessions, Event, Listed, Sent};
use crate::cloud::{CloudProgress, CloudState, CloudStep};
use crate::code::cloud_children::tests::machine;
use crate::machines::CloudView;
use crate::outgoing::Place;

fn model(state: CloudState) -> CloudSessions {
    let mut model = CloudSessions::default();
    model.apply(Event::Machines(vec![machine("cm_1", "cs_1", state)]));
    model
}

/// Message `id` goes to `session` on `cm_1`.
fn sent(model: &mut CloudSessions, session: &str, id: &str) {
    model.apply(Event::Sent(Sent {
        id: id.into(),
        session: session.into(),
        machine: "cm_1".into(),
        text: format!("text of {id}"),
        after: None,
        place: Place::Queue,
    }));
}

fn listed(ids: &[&str]) -> Event {
    Event::Listed(vec![Listed {
        machine: "cm_1".into(),
        ids: ids.iter().map(|id| id.to_string()).collect(),
    }])
}

fn failed_wake() -> CloudView {
    let mut waking = machine("cm_1", "cs_1", CloudState::Sleeping);
    waking.progress = Some(CloudProgress {
        machine: "cm_1".into(),
        step: CloudStep::Start,
        detail: None,
        error: Some("The provider said no.".into()),
        code: None,
        wake: true,
    });
    waking
}

#[test]
fn a_session_works_from_the_send_until_its_machine_took_it_and_a_list_has_it() {
    let mut model = model(CloudState::Sleeping);
    sent(&mut model, "cs_1", "m_1");
    model.apply(Event::Machines(vec![machine("cm_1", "cs_1", CloudState::Ready)]));
    model.apply(listed(&["t_1", "cs_1"]));
    assert!(model.delivering("cs_1"), "listed before the machine took it");
    model.apply(Event::Taken("m_1".into()));
    assert!(model.delivering("cs_1"), "taken, and no list read since");
    assert_eq!(model.outgoing().waiting("cs_1").count(), 0, "it left the queue");
    model.apply(listed(&["t_1"]));
    assert!(model.delivering("cs_1"), "the list names another session");
    model.apply(listed(&["t_1", "cs_1"]));
    assert!(!model.delivering("cs_1"));
}

/// Each answer names its message. Before, the delivery was kept by session: the answer to a Continue button's send,
/// which never waits in the outbox, ended the person's message, and the next list read stopped the working line
/// while that message was still on its way.
#[test]
fn an_answer_ends_only_the_message_it_names() {
    let mut model = model(CloudState::Ready);
    sent(&mut model, "cs_1", "m_1");
    sent(&mut model, "cs_1", "m_2");
    model.apply(Event::Taken("m_continue".into()));
    model.apply(Event::Refused("m_other".into()));
    model.apply(listed(&["cs_1"]));
    assert!(model.delivering("cs_1"));
    let waiting: Vec<&str> = model.outgoing().waiting("cs_1").collect();
    assert_eq!(waiting, ["text of m_1", "text of m_2"]);

    model.apply(Event::Refused("m_2".into()));
    model.apply(Event::Taken("m_1".into()));
    assert_eq!(model.outgoing().waiting("cs_1").count(), 0);
    model.apply(listed(&["cs_1"]));
    assert!(!model.delivering("cs_1"));
}

#[test]
fn a_refused_send_a_failed_wake_or_a_gone_machine_ends_the_delivery() {
    let mut model = model(CloudState::Sleeping);
    sent(&mut model, "cs_1", "m_1");
    model.apply(Event::Refused("m_1".into()));
    assert!(!model.delivering("cs_1"));

    sent(&mut model, "cs_1", "m_2");
    model.apply(Event::Machines(vec![failed_wake()]));
    assert!(!model.delivering("cs_1"));

    sent(&mut model, "cs_1", "m_3");
    model.apply(Event::Machines(Vec::new()));
    assert!(!model.delivering("cs_1"));
}

#[test]
fn a_taken_message_settles_when_its_machine_sleeps_again() {
    let mut model = model(CloudState::Ready);
    model.apply(Event::Made {
        session: "t_1".into(),
        machine: "cm_1".into(),
    });
    model.apply(listed(&[]));
    assert!(model.delivering("t_1"), "not listed yet");
    model.apply(Event::Machines(vec![machine("cm_1", "cs_1", CloudState::Sleeping)]));
    model.apply(listed(&[]));
    assert!(!model.delivering("t_1"));
}

fn connected() -> CloudView {
    let mut connected = machine("cm_1", "cs_1", CloudState::Ready);
    connected.status = nexus_remote::machine::Status::Connected {
        host: nexus_workbench::api::HostInfo {
            version: "1.0.0".into(),
            protocol: 1,
            machine: "cloud".into(),
            org: None,
            features: Vec::new(),
        },
        update: None,
    };
    connected
}

fn woke(model: &mut CloudSessions, machine: CloudView) -> Vec<String> {
    model.apply(Event::Machines(vec![machine])).woke
}

/// A machine that answers after a sleep is reported once, so its open session's tabs read it again. One never seen
/// asleep, or one not connected yet, is not.
#[test]
fn a_machine_that_answers_after_a_sleep_wakes_once() {
    let mut model = CloudSessions::default();
    assert!(woke(&mut model, connected()).is_empty(), "never asleep");
    assert!(woke(&mut model, machine("cm_1", "cs_1", CloudState::Sleeping)).is_empty());
    assert!(
        woke(&mut model, machine("cm_1", "cs_1", CloudState::Ready)).is_empty(),
        "not connected yet"
    );
    assert_eq!(woke(&mut model, connected()), ["cm_1"]);
    assert!(woke(&mut model, connected()).is_empty(), "once");
}

#[test]
fn a_gone_machine_leaves_with_its_sessions() {
    let mut model = model(CloudState::Ready);
    sent(&mut model, "t_1", "m_1");
    model.apply(Event::Gone {
        machine: "cm_1".into(),
        sessions: HashSet::from(["t_1".to_string()]),
    });
    assert!(model.machines().is_empty());
    assert_eq!(model.sent_to().count(), 0);
}
