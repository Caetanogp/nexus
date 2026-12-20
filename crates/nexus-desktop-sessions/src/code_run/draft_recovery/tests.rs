use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nexus_remote::machine::{Backoff, Status};
use nexus_workbench::api::PROTOCOL;
use nexus_workbench::event::Delta;
use nexus_workbench::provider::{LocalProviders, LocalProvidersOptIn};
use nexus_workbench::session_scope::SessionScope;

use super::LocalRunner;
use crate::code_run::{
    Config, GpuiSecrets, ServiceSink, Store, Workbench, draft_admission::LOCAL_DRAFT_TEST, fixture_host,
};
use crate::machines::tests::{Fake, FakeLink, thread, until};
use crate::stream::{self, DraftStore};
use nexus_remote::machine::Remote;
use serde_json::json;

const ACTIVE: &str = "t-service-stream-active";
const BACKGROUND: &str = "t-service-stream-background";
const LOCAL: &str = "t-service-stream-local";
const FOREIGN: &str = "t-service-stream-foreign";
const IDLE: &str = "t-service-stream-idle";
const NEXT_SCOPE: &str = "t-service-stream-next-scope";
const FIRST_SCOPE: &str = "gateway|first";
const SECOND_SCOPE: &str = "gateway|second";

fn draft(thread: &str, text: &str, parent: Option<&str>) -> Delta {
    Delta {
        thread_id: thread.into(),
        id: "reply".into(),
        text: text.into(),
        parent: parent.map(str::to_string),
        offset: None,
    }
}

fn save_thread(data: &Path, id: &str, scope: &str) {
    let store = Store::open(&data.join(nexus_workbench::reader::STORE_FILE)).unwrap();
    let project = store.add_project(data, 1).unwrap();
    let mut summary = thread(id, "idle");
    summary["projectId"] = json!(project.id);
    store
        .insert_thread(&nexus_workbench::store::ThreadRecord {
            summary: serde_json::from_value(summary).unwrap(),
            native_id: format!("native-{id}"),
            native_started: false,
            scope: scope.into(),
            fork_from: None,
            seed: None,
            automatic_title: false,
            delivered_seq: 0,
            halt: None,
        })
        .unwrap();
}

fn connect_service(fake: Arc<Fake>, host: crate::code_run::GpuiHost) -> (Arc<ServiceSink>, Remote, Workbench) {
    let host = Arc::new(host);
    let runtime = tokio::runtime::Handle::current();
    host.start_draft_admission(&runtime);
    let workbench = Workbench::new(Store::in_memory().unwrap(), host.clone(), Config::default()).unwrap();
    let sink = Arc::new(ServiceSink {
        host: host.clone(),
        status: Arc::new(Mutex::new(Status::Connecting { attempt: 1 })),
        secrets: GpuiSecrets::new(
            workbench.clone(),
            runtime.clone(),
            host.data.join("secrets"),
            Arc::new(|| {}),
        ),
        runtime,
        remote: Default::default(),
        browser: Arc::new(|_| panic!("unexpected browser call")),
        ended: Arc::default(),
    });
    let remote = Remote::start(
        Arc::new(FakeLink(fake)),
        sink.clone(),
        Backoff {
            first: Duration::from_millis(10),
            max: Duration::from_millis(50),
            healthy: Duration::from_secs(60),
        },
    );
    sink.attach(remote.clone());
    (sink, remote, workbench)
}

#[tokio::test]
async fn service_reconnect_recovers_active_and_background_drafts_without_reading_the_transcript() {
    let _serial = LOCAL_DRAFT_TEST.lock().await;
    let fake = Fake::new(PROTOCOL);
    let mut background = thread(BACKGROUND, "idle");
    background["inBackground"] = json!(true);
    {
        let mut service = fake.host.lock().unwrap();
        service.threads = vec![thread(IDLE, "idle"), thread(ACTIVE, "running"), background];
        service.recovery_holds = serde_json::from_value(json!([
            { "thread": LOCAL, "activity": "subagent" },
            { "thread": FOREIGN, "activity": "turn" }
        ]))
        .unwrap();
    }
    for id in [IDLE, ACTIVE, BACKGROUND, LOCAL, FOREIGN] {
        fake.push_event(id, json!({ "kind": "read", "seq": 1 }));
        fake.host.lock().unwrap().reply_drafts.insert(
            id.into(),
            json!(draft(id, "Before disconnect", (id == BACKGROUND).then_some("child"))),
        );
    }

    let data = tempfile::tempdir().unwrap();
    for id in [ACTIVE, BACKGROUND, IDLE] {
        save_thread(data.path(), id, FIRST_SCOPE);
    }
    save_thread(data.path(), NEXT_SCOPE, SECOND_SCOPE);
    save_thread(data.path(), LOCAL, SessionScope::local_text());
    save_thread(data.path(), FOREIGN, "gateway|foreign");
    let mut host = fixture_host(Arc::new(|| None));
    host.data = data.path().to_path_buf();
    host.local_providers_opt_in = LocalProvidersOptIn::Enabled(LocalProviders {
        keys: Arc::new(nexus_desktop_core::provider_keys::OsProviderKeys),
    });
    host.swap_draft_scope(FIRST_SCOPE, || {});
    let (events, mut receiver) = futures::channel::mpsc::unbounded();
    host.events = Mutex::new(events);
    let (sink, remote, _) = connect_service(fake.clone(), host);
    let child = || stream::agent_texts(&DraftStore::Local, BACKGROUND, ["child"]);
    until("initial service drafts", || {
        stream::text(&DraftStore::Local, ACTIVE).as_deref() == Some("Before disconnect")
            && stream::text(&DraftStore::Local, LOCAL).as_deref() == Some("Before disconnect")
            && !child().is_empty()
    })
    .await;
    assert!(!remote.holds(ACTIVE) && !remote.holds(BACKGROUND));
    assert_eq!(stream::text(&DraftStore::Local, IDLE), None);
    assert_eq!(stream::text(&DraftStore::Local, FOREIGN), None);
    while receiver.try_recv().is_ok() {}

    fake.up.store(false, Ordering::SeqCst);
    remote.reconnect();
    until("disconnected service drafts to clear", || {
        stream::text(&DraftStore::Local, ACTIVE).is_none()
            && stream::text(&DraftStore::Local, LOCAL).is_none()
            && child().is_empty()
    })
    .await;
    // A non-stream status notification also arrives. Wait for the draft redraw itself.
    tokio::time::timeout(Duration::from_secs(5), async {
        use futures::StreamExt as _;
        while let Some(event) = receiver.next().await {
            if matches!(event, crate::code_run::CodeEvent::Streamed) {
                return;
            }
        }
        panic!("the service event channel closed");
    })
    .await
    .expect("the cleared drafts redraw");

    {
        let mut host = fake.host.lock().unwrap();
        host.reply_drafts
            .insert(ACTIVE.into(), json!(draft(ACTIVE, "After reconnect", None)));
        host.reply_drafts
            .insert(LOCAL.into(), json!(draft(LOCAL, "Local after reconnect", None)));
        host.reply_drafts.insert(
            BACKGROUND.into(),
            json!(draft(BACKGROUND, "Child after reconnect", Some("child"))),
        );
    }
    fake.up.store(true, Ordering::SeqCst);
    remote.reconnect();
    until("full replies after reconnect", || {
        stream::text(&DraftStore::Local, ACTIVE).as_deref() == Some("After reconnect")
            && stream::text(&DraftStore::Local, LOCAL).as_deref() == Some("Local after reconnect")
            && child() == [(String::from("child"), String::from("Child after reconnect"))]
    })
    .await;
    assert_eq!(
        fake.host.lock().unwrap().reply_refreshes,
        [ACTIVE, BACKGROUND, LOCAL, ACTIVE, BACKGROUND, LOCAL]
    );
    assert!(!remote.holds(ACTIVE) && !remote.holds(BACKGROUND));

    let old_scope = crate::code_run::source_guard(&sink.host);
    assert_eq!(sink.host.swap_draft_scope(SECOND_SCOPE, || {}), Some(true));
    assert!(
        remote
            .refresh_reply_if_current(ACTIVE, old_scope.as_ref())
            .await
            .is_err()
    );
    // The first push is outside the active scope, even though it uses the current connection.
    fake.push("wb:delta", json!(draft(ACTIVE, "Delayed first scope reply", None)));
    {
        let mut host = fake.host.lock().unwrap();
        host.threads.push(thread(NEXT_SCOPE, "running"));
        host.reply_drafts
            .insert(NEXT_SCOPE.into(), json!(draft(NEXT_SCOPE, "Current scope reply", None)));
    }
    LocalRunner::Service {
        remote: remote.clone(),
        generation: sink.host.service_draft_generation(),
    }
    .seed(&sink.host, &sink.runtime, sink.host.draft_scope_generation());
    until("current scope reply", || {
        stream::text(&DraftStore::Local, NEXT_SCOPE).as_deref() == Some("Current scope reply")
    })
    .await;
    assert_eq!(stream::text(&DraftStore::Local, ACTIVE), None);
    assert!(child().is_empty());
    assert_eq!(
        fake.host.lock().unwrap().reply_refreshes,
        [ACTIVE, BACKGROUND, LOCAL, ACTIVE, BACKGROUND, LOCAL, LOCAL, NEXT_SCOPE]
    );
    assert!(!remote.holds(ACTIVE));
    remote
        .call("wb_thread_page", json!({ "threadId": ACTIVE, "limit": 1 }))
        .await
        .expect("a normal latest page");
    assert!(!remote.holds(ACTIVE));
    remote.close();
}

#[tokio::test]
async fn a_local_view_replays_holds_when_the_service_lists_an_org() {
    let _serial = LOCAL_DRAFT_TEST.lock().await;
    let fake = Fake::new(PROTOCOL);
    let data = tempfile::tempdir().unwrap();
    let local = "t-local-view-replay";
    let org = "t-org-draft-hidden-from-local-view";
    save_thread(data.path(), local, SessionScope::local_text());
    save_thread(data.path(), org, FIRST_SCOPE);
    {
        let mut service = fake.host.lock().unwrap();
        service.threads = vec![thread(org, "running")];
        service.recovery_holds = serde_json::from_value(json!([
            { "thread": local, "activity": "turn" },
            { "thread": org, "activity": "turn" }
        ]))
        .unwrap();
        service
            .reply_drafts
            .insert(local.into(), json!(draft(local, "Local draft", None)));
        service
            .reply_drafts
            .insert(org.into(), json!(draft(org, "Org draft", None)));
    }
    let mut host = fixture_host(Arc::new(|| None));
    host.data = data.path().to_path_buf();
    host.swap_draft_scope(SessionScope::local_text(), || {});
    let (_sink, remote, _) = connect_service(fake.clone(), host);
    until("the local hold's reply", || {
        stream::text(&DraftStore::Local, local).as_deref() == Some("Local draft")
    })
    .await;
    assert_eq!(fake.host.lock().unwrap().reply_refreshes, [local]);
    assert_eq!(stream::text(&DraftStore::Local, org), None);
    remote.close();
}

#[tokio::test]
async fn a_service_reconnect_retries_a_failed_threads_read() {
    let _serial = LOCAL_DRAFT_TEST.lock().await;
    let fake = Fake::new(PROTOCOL);
    let data = tempfile::tempdir().unwrap();
    let id = "t-retry-service-replay";
    save_thread(data.path(), id, FIRST_SCOPE);
    {
        let mut service = fake.host.lock().unwrap();
        service.threads = vec![thread(id, "running")];
        service
            .reply_drafts
            .insert(id.into(), json!(draft(id, "Before drop", None)));
    }
    let mut host = fixture_host(Arc::new(|| None));
    host.data = data.path().to_path_buf();
    host.swap_draft_scope(FIRST_SCOPE, || {});
    let (_sink, remote, _) = connect_service(fake.clone(), host);
    until("the first draft", || {
        stream::text(&DraftStore::Local, id).as_deref() == Some("Before drop")
    })
    .await;
    fake.up.store(false, Ordering::SeqCst);
    remote.reconnect();
    until("the withdrawn draft", || stream::text(&DraftStore::Local, id).is_none()).await;
    {
        let mut service = fake.host.lock().unwrap();
        service.refuse_threads_once = true;
        service
            .reply_drafts
            .insert(id.into(), json!(draft(id, "After retry", None)));
    }
    fake.up.store(true, Ordering::SeqCst);
    remote.reconnect();
    until("a draft after the failed thread list", || {
        stream::text(&DraftStore::Local, id).as_deref() == Some("After retry")
    })
    .await;
    assert_eq!(fake.host.lock().unwrap().reply_refreshes, [id, id]);
    remote.close();
}

#[tokio::test]
async fn a_successful_service_sign_in_reloads_after_the_token_refreshes() {
    use crate::code_run::{Engine, GpuiMachine, hand_sign_in};
    use nexus_workbench::api::Api;

    let _serial = LOCAL_DRAFT_TEST.lock().await;
    let fake = Fake::new(PROTOCOL);
    let data = tempfile::tempdir().unwrap();
    let id = "t-replay-after-token-refresh";
    let gateway = "http://127.0.0.1:9";
    let old_scope = format!("{gateway}|old");
    let new_scope = format!("{gateway}|new");
    save_thread(data.path(), id, &new_scope);
    nexus_client::install_tls();
    let client = |token: &str| nexus_client::Client::new(crate::gateway::client_options(gateway, Some(token.into())));
    let active = Arc::new(Mutex::new(client("nxc_before")));
    let mut host = fixture_host(Arc::new({
        let active = active.clone();
        move || Some(active.lock().unwrap().clone())
    }));
    host.sign_in.write().unwrap().gateway = gateway.into();
    host.data = data.path().to_path_buf();
    host.swap_draft_scope(&old_scope, || {});
    let (sink, remote, workbench) = connect_service(fake.clone(), host);
    until("service connection", || {
        matches!(remote.status(), Status::Connected { .. })
    })
    .await;
    sink.host.swap_draft_scope(&new_scope, || {});
    fake.hold_sign_in.store(true, Ordering::SeqCst);
    let machine = Arc::new(GpuiMachine {
        host: sink.host.clone(),
        home: data.path().into(),
    });
    let engine = Engine::service(Arc::new(Api::new(workbench, machine)), remote.clone());
    assert!(hand_sign_in(&engine, &sink.host, &sink.runtime));
    tokio::time::timeout(Duration::from_secs(5), fake.sign_in_held.notified())
        .await
        .expect("sign-in is in flight");
    *active.lock().unwrap() = client("nxc_after");
    {
        let mut service = fake.host.lock().unwrap();
        service.threads = vec![thread(id, "running")];
        service
            .reply_drafts
            .insert(id.into(), json!(draft(id, "Reply after sign-in", None)));
    }
    fake.release.notify_one();
    until("the current scope's reply", || {
        stream::text(&DraftStore::Local, id).as_deref() == Some("Reply after sign-in")
    })
    .await;
    assert_eq!(fake.host.lock().unwrap().reply_refreshes, [id]);
    remote.close();
}
