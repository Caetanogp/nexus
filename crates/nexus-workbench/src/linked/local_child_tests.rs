use serde_json::json;

use super::*;

#[test]
fn a_queue_entry_reads_gateways_session_and_its_inputs() {
    let queued: Vec<Queued> = serde_json::from_value(json!([{
        "session": session_json("cs_1", "c-1", "acme/site"),
        "inputs": [{"seq": 2, "kind": "stop", "text": null}, {"seq": 1, "kind": "start", "text": "Fix it."}],
    }]))
    .expect("queue");
    let entry = &queued[0];
    assert_eq!(entry.session.location, Some(nexus_client::sessions::Location::Local));
    assert_eq!(entry.session.computer.as_ref().map(|c| c.id.as_str()), Some("c-1"));
    assert_eq!(entry.inputs[1].kind, InputKind::Start);
    assert_eq!(entry.inputs[1].text.as_deref(), Some("Fix it."));
    assert_eq!(entry.inputs[0].text, None);
}

#[test]
fn a_session_always_starts_the_same_thread_and_another_session_another() {
    let one = thread_request_id("cs_1");
    assert_eq!(one, thread_request_id("cs_1"));
    assert_ne!(one, thread_request_id("cs_2"));
    assert!(
        crate::creation_thread_id(&one).is_ok(),
        "a creation id the workbench takes"
    );
}

#[test]
fn a_confirmation_sends_only_what_it_has() {
    let started = Delivered {
        fencing_token: 7,
        seq: 1,
        thread_id: Some("t_1".into()),
        error: None,
    };
    assert_eq!(
        serde_json::to_value(&started).expect("body"),
        json!({"fencingToken": 7, "seq": 1, "threadId": "t_1"})
    );
}

#[test]
fn a_store_made_before_turns_were_reported_keeps_its_children_and_reports_from_zero() {
    let dir = std::env::temp_dir().join(format!("nexus-local-child-migrate-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).expect("folder");
    let path = dir.join("workbench.sqlite3");
    {
        let db = rusqlite::Connection::open(&path).expect("old store");
        db.execute_batch(
            "create table local_children (session_id text primary key, thread_id text not null unique);
             insert into local_children values ('cs_old', 't_old');",
        )
        .expect("the table as it first shipped");
    }
    let store = crate::store::Store::open(&path).expect("opens");
    let children = store.reporting_children().expect("reads its children");
    assert_eq!(children.len(), 1);
    assert_eq!(
        (children[0].session_id.as_str(), children[0].reported_seq),
        ("cs_old", 0)
    );
    store.set_local_child_reported("cs_old", 9).expect("marks");
    assert_eq!(store.reporting_children().expect("reads")[0].reported_seq, 9);
    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn only_missing_child_choices_get_defaults() {
    let mut session: LocalSession = serde_json::from_value(session_json("cs_1", "c", "repo")).expect("session");
    session.agent = None;
    session.payer = None;
    assert_eq!(child_identity(&session), Ok((SessionAgent::Claude, Via::Nexus)));
    for (agent, payer) in [("future", "plan"), ("claude", "other"), ("future", "other")] {
        session.agent = Some(agent.into());
        session.payer = Some(payer.into());
        assert!(child_identity(&session).is_err());
    }
}

#[test]
fn local_acp_cannot_be_a_linked_child() {
    let mut session: LocalSession = serde_json::from_value(session_json("cs_1", "c", "repo")).expect("session");
    for agent in [
        SessionAgent::Acp.as_str().to_owned(),
        crate::acp_profile::ProfileId::generate().to_string(),
    ] {
        session.agent = Some(agent);
        assert_eq!(child_identity(&session), Err(crate::local_acp::LOCAL_ONLY.into()));
    }
}
