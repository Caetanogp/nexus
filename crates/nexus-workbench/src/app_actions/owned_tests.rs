//! `Owned` against a synced session: reading its owner takes the store lock twice, one after the other.

use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use futures::future::BoxFuture;
use serde_json::json;

use super::super::{action, run_store};
use super::Owned;
use crate::Workbench;
use crate::event::{ThreadSummary, Usage};
use crate::session_sync::{Backend, Batch, ContentKey, ContentPolicy, Identity, Policy};
use crate::store::{Store, ThreadRecord};
use crate::{Config, Emit, Host, Launch, LaunchRequest, ProcessEnd, Result};

const SCOPE: &str = "gw|org";

/// Signed in as `me`. Only who it is matters here: nothing in these tests reaches Gateway.
struct SignedIn(Identity);

impl Backend for SignedIn {
    fn identity(&self) -> &Identity {
        &self.0
    }
    fn allow_local_cache(&self) -> bool {
        true
    }
    fn policy(&self) -> BoxFuture<'_, Result<Policy>> {
        unreachable!("no Gateway here")
    }
    fn head(&self, _: &str) -> BoxFuture<'_, Result<Option<u64>>> {
        unreachable!("no Gateway here")
    }
    fn key(&self, _: &str, _: Option<u64>, _: ContentPolicy) -> BoxFuture<'_, Result<Arc<dyn ContentKey>>> {
        unreachable!("no Gateway here")
    }
    fn append(&self, _: Batch) -> BoxFuture<'_, Result<u64>> {
        unreachable!("no Gateway here")
    }
    fn delete(&self, _: &str) -> BoxFuture<'_, Result<()>> {
        unreachable!("no Gateway here")
    }
}

struct Synced(Arc<SignedIn>);

impl Host for Synced {
    fn session_sync(&self) -> Option<Arc<dyn Backend>> {
        Some(self.0.clone())
    }
    fn launch(&self, _: LaunchRequest) -> BoxFuture<'static, Result<Launch>> {
        Box::pin(async { Err("no launches here".into()) })
    }
    fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        Box::pin(async { true })
    }
    fn price(&self, _: &str, _: &Usage) -> Option<f64> {
        None
    }
    fn emit(&self, _: Emit) {}
}

fn record(id: &str, project_id: &str) -> ThreadRecord {
    let summary: ThreadSummary = serde_json::from_value(json!({
        "id": id, "projectId": project_id, "title": "Synced", "agent": "claude", "model": null,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [],
        "contextTokens": null, "contextWindow": null, "createdAt": 1, "updatedAt": 1, "archived": false,
    }))
    .expect("a summary");
    ThreadRecord {
        summary,
        native_id: "n".into(),
        native_started: false,
        scope: SCOPE.into(),
        fork_from: None,
        seed: None,
        automatic_title: false,
        delivered_seq: 0,
        halt: None,
    }
}

#[test]
fn listing_a_synced_session_takes_the_store_once_at_a_time() {
    let dir = std::env::temp_dir().join(format!("nexus-owned-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).expect("a folder");
    let me = Identity {
        scope: SCOPE.into(),
        user: "me".into(),
    };
    let config = Config {
        scope: SCOPE.into(),
        shell: crate::process::Shell::sh(),
        ..Config::default()
    };
    // A file store: an in-memory one is not persistent, and keeps no sync targets.
    let store = Store::open(&dir.join("store.sqlite3")).expect("a store");
    let workbench =
        Workbench::new(store, Arc::new(Synced(Arc::new(SignedIn(me.clone())))), config).expect("a workbench");
    let project = workbench.add_project(&dir).expect("a project");
    workbench
        .store()
        .insert_thread(&record("a", &project.id))
        .expect("saved");
    workbench.store().sync_register("a", &me).expect("registered");
    assert!(
        workbench.store().sync_target("a").expect("read").is_some(),
        "the session is synced"
    );

    // On another thread: taking the lock twice blocks forever, so the test must not wait on it.
    let (done, finished) = mpsc::channel();
    let listing = workbench.clone();
    std::thread::spawn(move || {
        let listed = run_store(
            &listing,
            &Owned::new(&listing),
            action("session.list").expect("an action"),
            &json!({}),
        );
        done.send(listed.map(|outcome| outcome.result)).ok();
    });
    let listed = finished
        .recv_timeout(Duration::from_secs(10))
        .expect("session.list ends: it waited on the store lock its own thread held")
        .expect("listed");
    let ids: Vec<&str> = listed["sessions"]
        .as_array()
        .expect("a list")
        .iter()
        .filter_map(|row| row["id"].as_str())
        .collect();
    assert_eq!(ids, ["a"], "the signed-in person owns the synced session");
    std::fs::remove_dir_all(&dir).ok();
}
