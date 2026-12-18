//! The desktop app's own background service on every system, Windows too: started as the app starts it
//! (nexus-remote's `LocalService`, here with `nexus-host local`), reached through a `Remote` (over its Unix socket, or
//! on Windows its loopback port and token), reached again after a dropped connection, and stopped as the app stops
//! it (SIGTERM, or `host_stop` on Windows). No agent and no network: tests/local.rs runs the full service on Unix.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use nexus_remote::client::Pushed;
use nexus_remote::local::LocalService;
use nexus_remote::machine::{Backoff, Remote, Sink, Status};
use serde_json::{Value, json};
use tokio::sync::mpsc;

/// Hears the relay's statuses.
struct Statuses(mpsc::UnboundedSender<Status>);

impl Sink for Statuses {
    fn push(&self, _: &Pushed) {}
    fn status(&self, status: &Status) {
        let _ = self.0.send(status.clone());
    }
}

/// The app's service in `root`, signed in to a Gateway that is not there (nothing here calls it).
fn service(root: &Path) -> LocalService {
    let home = root.join("home");
    let _ = std::fs::create_dir_all(&home);
    let home = home.to_string_lossy().into_owned();
    let sign_in = json!({ "gateway": "http://127.0.0.1:9", "token": "nxc_app", "scope": "http://127.0.0.1:9|acme" });
    LocalService {
        program: PathBuf::from(env!("CARGO_BIN_EXE_nexus-host")),
        command: vec!["local".into()],
        data: root.join("data"),
        socket: root.join("run").join("s.sock"),
        worktrees: Some(root.join("wt")),
        reviews: Some(root.join("rv")),
        idle_exit: Duration::from_secs(120),
        app_program: None,
        env: vec![
            ("HOME".into(), home.clone()),
            ("USERPROFILE".into(), home),
            // No login shell to ask for `PATH`.
            ("SHELL".into(), String::new()),
        ],
        version: None,
        sign_in: Arc::new(move || Some(sign_in.clone())),
    }
}

/// Stops the service when the test ends, passed or not.
struct StopService(LocalService);

impl Drop for StopService {
    fn drop(&mut self) {
        let local = self.0.clone();
        let _ = std::thread::spawn(move || {
            let runtime = tokio::runtime::Runtime::new().expect("runtime");
            runtime.block_on(local.stop())
        })
        .join();
    }
}

/// Waits for the relay to say it is connected.
async fn connected(statuses: &mut mpsc::UnboundedReceiver<Status>) {
    tokio::time::timeout(Duration::from_secs(60), async {
        while let Some(status) = statuses.recv().await {
            if matches!(status, Status::Connected { .. }) {
                return;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the service never connected"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_app_starts_reaches_and_stops_its_service() {
    let root = std::env::temp_dir().join(format!("nexus-host-local-service-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let local = service(&root);
    let _stop = StopService(local.clone());

    // The app starts it, and says hello with its token.
    let (tx, mut statuses) = mpsc::unbounded_channel();
    let fast = Backoff {
        first: Duration::from_millis(50),
        max: Duration::from_millis(200),
        healthy: Duration::from_secs(60),
    };
    let app = Remote::start(Arc::new(local.clone()), Arc::new(Statuses(tx)), fast);
    connected(&mut statuses).await;
    assert!(local.is_running());
    let status = app.call("host_status", Value::Null).await;
    assert!(status.is_ok(), "{status:?}");

    // A dropped connection is reached again, the same service.
    app.drop_connection();
    connected(&mut statuses).await;
    assert!(app.call("host_status", Value::Null).await.is_ok());

    // The app stops it; it lets go of its lock and of the event log.
    app.close();
    assert_eq!(local.stop().await, Ok(true));
    assert!(!local.is_running());
    let store = nexus_workbench::owner::StoreOwner::take(&local.data);
    assert!(store.is_ok(), "the service let go of the store");
    drop(store);
    let _ = std::fs::remove_dir_all(root);
}
