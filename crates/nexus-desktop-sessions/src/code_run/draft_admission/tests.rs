use nexus_workbench::event::WbEvent;

use super::*;
use crate::code_run::fixture_host;

const SCOPE: &str = "gateway|draft-admission";
const THREAD: &str = "t-draft-admission";

fn delta(id: &str, text: &str, offset: Option<u64>) -> Delta {
    Delta {
        thread_id: THREAD.into(),
        id: id.into(),
        text: text.into(),
        parent: None,
        offset,
    }
}

#[test]
fn scope_lookup_retries_and_keeps_suffixes_and_boundaries_in_order() {
    let _serial = LOCAL_DRAFT_TEST.blocking_lock();
    let host = fixture_host(Arc::new(|| None));
    host.swap_draft_scope(SCOPE, || {});
    let source = LocalDraftSource::InProcess;

    host.admit_draft(source, &delta("first", "Unverified", None));
    let failed = host.next_draft_scope().expect("first full draft needs a lookup");
    host.admit_draft(source, &delta("first", " pending", Some(10)));
    host.finish_draft_scope(failed, None);
    assert!(
        host.next_draft_scope().is_none(),
        "a staged suffix cannot schedule a retry"
    );
    host.admit_draft(source, &delta("first", " suffix", Some(10)));
    assert!(host.next_draft_scope().is_none(), "a suffix cannot start a retry");

    host.admit_draft(source, &delta("first", "New full draft", None));
    let retry = host.next_draft_scope().expect("next full draft retries the lookup");
    host.settle_draft(
        source,
        &StoredEvent {
            thread_id: THREAD.into(),
            seq: 1,
            at: 1,
            event: WbEvent::Text {
                id: "first".into(),
                text: "Final".into(),
                parent: None,
            },
        },
    );
    host.admit_draft(source, &delta("second", "🦀", None));
    host.admit_draft(source, &delta("second", " kept", Some(2)));
    assert_eq!(crate::stream::text(&DraftStore::Local, THREAD), None);
    host.finish_draft_scope(retry, Some(SessionScope::from(SCOPE)));
    assert_eq!(
        crate::stream::text(&DraftStore::Local, THREAD).as_deref(),
        Some("🦀 kept")
    );
    host.stop_draft_admission();
}

#[test]
fn a_failed_lookup_keeps_a_new_prefix_and_its_suffix() {
    use nexus_workbench::{Emit, Host as _};

    let _serial = LOCAL_DRAFT_TEST.blocking_lock();
    let host = fixture_host(Arc::new(|| None));
    host.swap_draft_scope(SCOPE, || {});

    host.emit(Emit::Delta(delta("first", "Unverified", None)));
    let old = host.next_draft_scope().expect("first full draft needs a lookup");
    host.emit(Emit::Event(StoredEvent {
        thread_id: THREAD.into(),
        seq: 1,
        at: 1,
        event: WbEvent::Text {
            id: "first".into(),
            text: "Final".into(),
            parent: None,
        },
    }));
    host.emit(Emit::Delta(delta("second", "🦀", None)));
    host.emit(Emit::Delta(delta("second", " kept", Some(2))));

    host.finish_draft_scope(old, None);
    assert_eq!(crate::stream::text(&DraftStore::Local, THREAD), None);
    let retry = host.next_draft_scope().expect("new prefix needs a fresh lookup");
    host.finish_draft_scope(retry, Some(SessionScope::from(SCOPE)));
    assert_eq!(
        crate::stream::text(&DraftStore::Local, THREAD).as_deref(),
        Some("🦀 kept")
    );
    assert!(host.next_draft_scope().is_none());
    host.stop_draft_admission();
}

#[test]
fn a_scope_round_trip_fences_an_in_flight_lookup() {
    let _serial = LOCAL_DRAFT_TEST.blocking_lock();
    let host = fixture_host(Arc::new(|| None));
    host.swap_draft_scope(SCOPE, || {});
    let source = LocalDraftSource::InProcess;
    host.admit_draft(source, &delta("reply", "Old", None));
    let old = host.next_draft_scope().expect("old draft lookup");
    host.swap_draft_scope("gateway|other", || {});
    host.swap_draft_scope(SCOPE, || {});
    host.admit_draft(source, &delta("reply", "Current", None));
    let current = host.next_draft_scope().expect("current draft lookup");

    host.finish_draft_scope(old, Some(SessionScope::from(SCOPE)));
    assert_eq!(crate::stream::text(&DraftStore::Local, THREAD), None);
    host.finish_draft_scope(current, Some(SessionScope::from(SCOPE)));
    assert_eq!(host.swap_draft_scope(SCOPE, || {}), None);
    assert_eq!(
        crate::stream::text(&DraftStore::Local, THREAD).as_deref(),
        Some("Current")
    );
    host.stop_draft_admission();
}

#[test]
fn scope_switch_hides_drafts_and_keeps_their_prefixes_for_return() {
    let _serial = LOCAL_DRAFT_TEST.blocking_lock();
    let host = fixture_host(Arc::new(|| None));
    host.swap_draft_scope(SCOPE, || {});
    let source = LocalDraftSource::InProcess;
    let scope = SessionScope::from(SCOPE);

    host.admit_draft(source, &delta("reply", "Prefix", None));
    let lookup = host.next_draft_scope().expect("first lookup");
    host.finish_draft_scope(lookup, Some(scope.clone()));

    assert_eq!(host.swap_draft_scope("gateway|other", || {}), Some(true));
    assert_eq!(crate::stream::text(&DraftStore::Local, THREAD), None);
    let lookup = host.next_draft_scope().expect("scope recheck while away");
    host.finish_draft_scope(lookup, Some(scope.clone()));
    host.admit_draft(source, &delta("reply", " and", Some(6)));
    host.admit_draft(
        LocalDraftSource::Service(host.service_draft_generation()),
        &delta("reply", "", None),
    );
    host.admit_draft(source, &delta("withdrawn", "Discarded", None));
    host.admit_draft(source, &delta("withdrawn", "", None));
    assert_eq!(crate::stream::text(&DraftStore::Local, THREAD), None);

    host.swap_draft_scope(SCOPE, || {});
    let lookup = host.next_draft_scope().expect("scope recheck on return");
    host.admit_draft(source, &delta("reply", " suffix", Some(10)));
    host.finish_draft_scope(lookup, Some(scope));
    assert_eq!(
        crate::stream::text(&DraftStore::Local, THREAD).as_deref(),
        Some("Prefix and suffix")
    );
    host.stop_draft_admission();
}

#[test]
fn shutdown_revokes_queued_and_in_flight_lookups() {
    let _serial = LOCAL_DRAFT_TEST.blocking_lock();
    let host = fixture_host(Arc::new(|| None));
    host.swap_draft_scope(SCOPE, || {});
    let source = LocalDraftSource::InProcess;
    let scope = SessionScope::from(SCOPE);

    host.admit_draft(source, &delta("reply", "In flight", None));
    let in_flight = host.next_draft_scope().expect("in-flight lookup");
    let mut queued = delta("reply", "Queued", None);
    queued.thread_id = "t-draft-admission-queued".into();
    host.admit_draft(source, &queued);

    host.stop_draft_admission();
    host.admit_draft(source, &delta("reply", "Late callback", None));
    assert!(host.next_draft_scope().is_none());
    assert_eq!(crate::stream::text(&DraftStore::Local, THREAD), None);

    // An update that cannot relaunch reopens admission on the same host.
    host.resume_draft_admission();
    assert!(host.next_draft_scope().is_none(), "shutdown discarded both prefixes");
    host.admit_draft(source, &delta("reply", "After resume", None));
    let current = host.next_draft_scope().expect("lookup after resume");
    host.finish_draft_scope(in_flight, Some(scope.clone()));
    assert_eq!(crate::stream::text(&DraftStore::Local, THREAD), None);
    host.finish_draft_scope(current, Some(scope));
    assert_eq!(
        crate::stream::text(&DraftStore::Local, THREAD).as_deref(),
        Some("After resume")
    );
    host.stop_draft_admission();
}

#[tokio::test]
async fn dropping_the_host_wakes_a_parked_reader() {
    let host = Arc::new(fixture_host(Arc::new(|| None)));
    let worker = read_draft_scopes(Arc::downgrade(&host), host.draft_admission.wake.clone());
    futures::pin_mut!(worker);
    assert!(futures::poll!(&mut worker).is_pending());
    drop(host);
    assert!(futures::poll!(&mut worker).is_ready());
}

#[tokio::test]
async fn the_producer_callback_publishes_a_verified_draft_through_the_reader() {
    use futures::StreamExt as _;
    use nexus_workbench::store::{Store, ThreadRecord};
    use nexus_workbench::{Emit, Host as _};
    use serde_json::json;

    let _serial = LOCAL_DRAFT_TEST.lock().await;
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(&data.path().join(nexus_workbench::reader::STORE_FILE)).unwrap();
    let project = store.add_project(data.path(), 1).unwrap();
    store
        .insert_thread(&ThreadRecord {
            summary: serde_json::from_value(json!({
                "id": THREAD, "projectId": project.id, "title": "Draft", "agent": "claude",
                "model": null, "permissionMode": "default", "via": "nexus", "status": "idle",
                "costUsd": 0.0, "nexusSessions": [], "createdAt": 1, "updatedAt": 1, "archived": false
            }))
            .unwrap(),
            native_id: "draft-admission-fixture".into(),
            native_started: false,
            scope: SCOPE.into(),
            fork_from: None,
            seed: None,
            automatic_title: false,
            delivered_seq: 0,
            halt: None,
        })
        .unwrap();
    drop(store);

    let mut host = fixture_host(Arc::new(|| None));
    host.data = data.path().to_path_buf();
    host.swap_draft_scope(SCOPE, || {});
    let (send, mut events) = futures::channel::mpsc::unbounded();
    host.events = Mutex::new(send);
    let host = Arc::new(host);
    host.start_draft_admission(&tokio::runtime::Handle::current());

    host.emit(Emit::Delta(delta("reply", "Verified", None)));
    let event = tokio::time::timeout(std::time::Duration::from_secs(5), events.next())
        .await
        .expect("the background reader publishes the draft");
    assert!(matches!(event, Some(crate::code_run::CodeEvent::Streamed)));
    assert_eq!(
        crate::stream::text(&DraftStore::Local, THREAD).as_deref(),
        Some("Verified")
    );
    host.stop_draft_admission();
}

#[test]
fn a_service_disconnect_fences_the_old_draft_and_scope_lookup() {
    let _serial = LOCAL_DRAFT_TEST.blocking_lock();
    let host = fixture_host(Arc::new(|| None));
    host.swap_draft_scope(SCOPE, || {});
    let service = LocalDraftSource::Service(host.service_draft_generation());
    host.admit_draft(service, &delta("reply", "Old service draft", None));
    let old = host.next_draft_scope().expect("old service lookup");

    host.disconnect_service_drafts();
    let source = LocalDraftSource::Service(host.service_draft_generation());
    host.admit_draft(source, &delta("reply", "Recovered draft", None));
    let current = host.next_draft_scope().expect("new service lookup");
    assert!(!host.retire_draft_from(service, THREAD, DraftTarget::All));
    host.finish_draft_scope(old, Some(SessionScope::from(SCOPE)));
    assert_eq!(crate::stream::text(&DraftStore::Local, THREAD), None);
    host.finish_draft_scope(current, Some(SessionScope::from(SCOPE)));

    assert!(!host.admit_draft(service, &delta("reply", "Stale full draft", None)));
    assert_eq!(
        crate::stream::text(&DraftStore::Local, THREAD).as_deref(),
        Some("Recovered draft")
    );
    let mut staged = delta("staged", "Unverified", None);
    staged.thread_id = "t-staged-service".into();
    host.admit_draft(source, &staged);
    let mut local = delta("local", "Local draft", None);
    local.thread_id = "t-kept-in-process".into();
    host.admit_draft(LocalDraftSource::InProcess, &local);

    host.disconnect_service_drafts();
    assert_eq!(crate::stream::text(&DraftStore::Local, THREAD), None);
    let kept = host.next_draft_scope().expect("the pending local draft survives");
    assert_eq!(kept.thread, local.thread_id);
    host.finish_draft_scope(kept, Some(SessionScope::from(SCOPE)));
    assert_eq!(
        crate::stream::text(&DraftStore::Local, &local.thread_id).as_deref(),
        Some("Local draft")
    );
    assert!(
        host.next_draft_scope().is_none(),
        "the staged service draft was dropped"
    );
    host.stop_draft_admission();
}

#[tokio::test]
async fn a_replayed_service_boundary_retires_a_draft_still_waiting_for_scope() {
    use std::time::Duration;

    use futures::StreamExt as _;
    use nexus_remote::machine::{Backoff, Remote, Status};
    use nexus_workbench::api::PROTOCOL;
    use serde_json::json;

    use crate::code_run::{CodeEvent, Config, GpuiSecrets, ServiceSink, Store, Workbench};
    use crate::machines::tests::{Fake, FakeLink, until};

    let _serial = LOCAL_DRAFT_TEST.lock().await;
    let data = tempfile::tempdir().expect("create a service fixture directory");
    let mut host = fixture_host(Arc::new(|| None));
    host.swap_draft_scope(SCOPE, || {});
    let (events, mut receiver) = futures::channel::mpsc::unbounded();
    host.events = Mutex::new(events);
    let host = Arc::new(host);
    let runtime = tokio::runtime::Handle::current();
    let store = Store::in_memory().expect("open the service fixture store");
    let workbench = Workbench::new(store, host.clone(), Config::default()).expect("create the service workbench");
    let sink = Arc::new(ServiceSink {
        host: host.clone(),
        status: Arc::new(Mutex::new(Status::Connecting { attempt: 1 })),
        secrets: GpuiSecrets::new(workbench, runtime.clone(), data.path().join("secrets"), Arc::new(|| {})),
        runtime,
        remote: Default::default(),
        browser: Arc::new(|_| panic!("unexpected browser call")),
        ended: Arc::default(),
    });

    let fake = Fake::new(PROTOCOL);
    fake.push_event(
        THREAD,
        json!({"kind":"text", "id":"reply", "text":"Final", "parent":null}),
    );
    let remote = Remote::start(Arc::new(FakeLink(fake.clone())), sink, Backoff::default());
    until("connected", || matches!(remote.status(), Status::Connected { .. })).await;
    let page = remote
        .call("wb_thread_page", json!({"threadId":THREAD, "limit":1}))
        .await
        .expect("read the durable boundary first");
    let boundary = page["events"][0].clone();
    let seq = boundary["seq"].as_i64().expect("durable boundary sequence");
    remote.note_transcript_read(THREAD, Some((seq, seq)));

    fake.push("wb:delta", json!(delta("reply", "Waiting for scope", None)));
    let mut child = delta("child", "Child draft", None);
    child.parent = Some("call".into());
    fake.push("wb:delta", json!(child));
    until("the first draft needs a scope lookup", || {
        host.next_draft_scope().is_some()
    })
    .await;
    let lookup = host.next_draft_scope().expect("pending lookup");
    while receiver.try_recv().is_ok() {}
    fake.push("wb:event", boundary.clone());
    // An unrelated push reports a change once the preceding boundary has passed the sink.
    fake.push("test:fence", json!(null));
    let changed = tokio::time::timeout(Duration::from_secs(5), receiver.next())
        .await
        .expect("the relay drains the boundary");
    assert!(matches!(changed, Some(CodeEvent::Changed)));

    host.finish_draft_scope(lookup, Some(SessionScope::from(SCOPE)));
    assert_eq!(crate::stream::text(&DraftStore::Local, THREAD), None);

    assert_eq!(
        crate::stream::agent_texts(&DraftStore::Local, THREAD, ["call"]),
        [(String::from("call"), String::from("Child draft"))]
    );

    fake.push("wb:delta", json!(delta("reply", "Fresh", None)));
    fake.push("wb:event", boundary);
    fake.push("wb:delta", json!(delta("reply", " draft", Some(5))));
    until("the fresh draft survives the duplicate", || {
        crate::stream::text(&DraftStore::Local, THREAD).as_deref() == Some("Fresh draft")
    })
    .await;
    remote.close();
}
