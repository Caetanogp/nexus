use super::tests::delta;
use super::*;

#[test]
fn a_new_source_needs_a_draft_start_and_owns_its_boundaries() {
    let mut streams = Streams::default();
    let local = DraftSource::InProcess;
    let service = DraftSource::BackgroundService;
    let landed = WbEvent::Text {
        id: "reply".into(),
        text: "Final".into(),
        parent: None,
    };

    assert!(streams.delta_from(&local, &delta("reply", "Local", None)));
    assert!(!streams.delta_from(&service, &delta("reply", " tail", Some(5))));
    assert!(!streams.event_from(&service, "t", &landed));
    assert_eq!(streams.text(&DraftStore::Local, "t").as_deref(), Some("Local"));

    assert!(streams.delta_from(&service, &delta("reply", "Service", Some(0))));
    assert!(!streams.event_from(&local, "t", &landed));
    assert_eq!(streams.text(&DraftStore::Local, "t").as_deref(), Some("Service"));
    assert!(streams.event_from(&service, "t", &landed));
    assert_eq!(streams.text(&DraftStore::Local, "t"), None);
}

#[test]
fn a_stale_withdrawal_leaves_the_current_source_in_control() {
    let mut streams = Streams::default();
    let local = DraftSource::InProcess;
    let service = DraftSource::BackgroundService;
    let withdrawal = delta("reply", "", None);

    assert!(streams.delta_from(&local, &delta("reply", "Local", None)));
    assert!(streams.delta_from(&service, &delta("reply", "Service", Some(0))));
    assert!(!streams.delta_from(&local, &withdrawal));
    assert!(streams.delta_from(&service, &delta("reply", " reply", Some(7))));
    assert_eq!(streams.text(&DraftStore::Local, "t").as_deref(), Some("Service reply"));
    assert!(streams.delta_from(&service, &withdrawal));
    assert_eq!(streams.text(&DraftStore::Local, "t"), None);
}

#[test]
fn clearing_a_service_preserves_local_and_machine_drafts() {
    let mut streams = Streams::default();
    let service = DraftSource::BackgroundService;
    let server = DraftSource::Machine("server".into());
    let mut local = delta("local", "Local", None);
    local.thread_id = "local".into();
    let mut remote = delta("remote", "Server", None);
    remote.thread_id = "remote".into();
    assert!(streams.delta_from(&DraftSource::InProcess, &local));
    assert!(streams.delta_from(&server, &remote));
    assert!(streams.delta_from(&service, &delta("reply", "Service", None)));

    assert!(streams.clear_source(&service));
    assert!(!streams.delta_from(&service, &delta("reply", " late tail", Some(7))));
    assert_eq!(streams.text(&DraftStore::Local, "t"), None);
    assert_eq!(streams.text(&DraftStore::Local, "local").as_deref(), Some("Local"));
    assert_eq!(streams.text(&server.store(), "remote").as_deref(), Some("Server"));
}

#[test]
fn same_thread_in_distinct_stores_keeps_both_drafts_and_suffixes() {
    let mut streams = Streams::default();
    let service = DraftSource::BackgroundService;
    let machine = DraftSource::Machine("server".into());
    let remote = machine.store();
    let mut child = delta("reply", "Child", None);
    child.parent = Some("call".into());
    assert!(streams.delta_from(&machine, &child));
    assert!(streams.delta_from(&service, &delta("reply", "Lead", None)));

    child.offset = Some(5);
    child.text = " reply".into();
    assert!(streams.delta_from(&machine, &child));
    assert!(streams.delta_from(&service, &delta("reply", " reply", Some(4))));
    assert_eq!(streams.agent_text(&remote, "t", "call").as_deref(), Some("Child reply"));
    assert_eq!(streams.text(&DraftStore::Local, "t").as_deref(), Some("Lead reply"));
    assert_eq!(streams.text(&remote, "t"), None);
    assert_eq!(streams.agent_text(&DraftStore::Local, "t", "call"), None);

    let mut local_child = delta("reply", "Local child", None);
    local_child.parent = Some("call".into());
    assert!(streams.delta_from(&service, &local_child));
    let landed = WbEvent::Text {
        id: "reply".into(),
        text: "Final".into(),
        parent: Some("call".into()),
    };
    streams.settle(&DraftStore::Local, "t", [&landed]);
    assert_eq!(streams.agent_text(&DraftStore::Local, "t", "call"), None);
    assert_eq!(streams.agent_text(&remote, "t", "call").as_deref(), Some("Child reply"));
    streams.settle(&remote, "t", [&landed]);
    assert_eq!(streams.agent_text(&remote, "t", "call"), None);
    assert_eq!(streams.text(&DraftStore::Local, "t").as_deref(), Some("Lead reply"));
}
