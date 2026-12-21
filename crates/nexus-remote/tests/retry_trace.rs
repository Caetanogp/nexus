//! How a machine's connection retries, under paused time: each scenario prints its statuses with the second they
//! arrived, and counts the tries in a fixed window. Only the public API is used, so the same file runs on any commit.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use futures::{SinkExt, StreamExt};
use nexus_remote::CallError;
use nexus_remote::client::Pushed;
use nexus_remote::machine::{Backoff, Link, Opened, Remote, Sink, Status};
use serde_json::json;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message;

/// The window each scenario is watched for.
const WINDOW: Duration = Duration::from_secs(300);

struct Trace {
    start: Instant,
    seen: Mutex<Vec<String>>,
}

impl Sink for Trace {
    fn retire_draft(&self, _thread: &str, _target: nexus_workbench::draft_boundary::DraftTarget<'_>) {}

    fn push(&self, _: &Pushed) {}
    fn status(&self, status: &Status) {
        let at = self.start.elapsed().as_secs();
        let said = match status {
            Status::Connecting { attempt } => format!("connecting#{attempt}"),
            Status::Connected { .. } => "connected".into(),
            Status::Unreachable { retry_in_secs, .. } => format!("unreachable(retry_in={retry_in_secs})"),
            Status::NeedsUpdate { .. } => "needs_update".into(),
            Status::Updating => "updating".into(),
            Status::Closed => "closed".into(),
        };
        self.seen.lock().expect("trace").push(format!("{at}s {said}"));
    }
}

/// Fails its first `fail` tries (`error`), then opens a stream to a host that says hello and stays.
/// "Update now" takes `update_takes`.
struct Scripted {
    fail: u32,
    error: &'static str,
    tries: AtomicU32,
    update_takes: Duration,
}

impl Link for Scripted {
    fn open(&self) -> BoxFuture<'_, nexus_remote::Result<Opened>> {
        let n = self.tries.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            if n < self.fail {
                return Err(self.error.to_string());
            }
            let (client, server) = tokio::io::duplex(16 * 1024);
            nexus_task::spawn(async move {
                let Ok(mut socket) = tokio_tungstenite::accept_async(server).await else {
                    return;
                };
                let _ = socket.next().await;
                let hello = json!({ "hello": { "version": "trace", "protocol": nexus_workbench::api::PROTOCOL,
                    "machine": "trace", "org": null, "features": [] } });
                let _ = socket.send(Message::text(hello.to_string())).await;
                while let Some(Ok(frame)) = socket.next().await {
                    if frame.is_close() {
                        break;
                    }
                }
            });
            Ok(Opened {
                stream: Box::new(client),
                token: "t".into(),
                version: None,
                keep: None,
                protects_running_version: false,
                sign_in: None,
            })
        })
    }
    fn update(&self) -> BoxFuture<'_, nexus_remote::Result<()>> {
        let takes = self.update_takes;
        Box::pin(async move {
            tokio::time::sleep(takes).await;
            Ok(())
        })
    }
}

async fn scenario(name: &str, fail: u32, error: &'static str) -> (u32, Vec<String>) {
    let trace = Arc::new(Trace {
        start: Instant::now(),
        seen: Mutex::new(Vec::new()),
    });
    let link = Arc::new(Scripted {
        fail,
        error,
        tries: AtomicU32::new(0),
        update_takes: Duration::ZERO,
    });
    let remote = Remote::start(link.clone(), trace.clone(), Backoff::default());
    tokio::time::sleep(WINDOW).await;
    remote.close();
    let tries = link.tries.load(Ordering::SeqCst);
    let mut seen = trace.seen.lock().expect("trace").clone();
    println!(
        "TRACE {name}: tries={tries} in {}s: {}",
        WINDOW.as_secs(),
        seen.join(" | ")
    );
    // The window's end closes it: what came before is the scenario's.
    assert!(seen.pop().is_some_and(|s| s.ends_with("closed")));
    (tries, seen)
}

#[tokio::test(start_paused = true)]
async fn no_failure_connects_once() {
    let (tries, seen) = scenario("no_failure", 0, "").await;
    assert_eq!(tries, 1);
    assert!(seen.iter().any(|s| s.ends_with("connected")));
}

#[tokio::test(start_paused = true)]
async fn unreachable_for_three_steady_intervals_then_back() {
    // 1 + 2 + 4 + 8 + 16 s of ramp, then three 30 s waits, then the ninth try connects.
    let (tries, seen) = scenario("unreachable_3_intervals", 8, "no route to host").await;
    assert_eq!(tries, 9);
    assert_eq!(seen.iter().filter(|s| s.contains("retry_in=30")).count(), 3);
    assert!(seen.last().is_some_and(|s| s.ends_with("connected")));
}

#[tokio::test(start_paused = true)]
async fn unreachable_the_whole_window_never_gives_up() {
    let (tries, seen) = scenario("unreachable_window", u32::MAX, "no route to host").await;
    assert!(tries > 10, "{tries}");
    assert!(!seen.iter().any(|s| s.contains("retry_in=0")), "it gave up");
}

/// Its first try reaches a host that says hello and ends the stream after `lasts`; every later try fails.
struct DropsSoon {
    lasts: Duration,
    tries: AtomicU32,
}

impl Link for DropsSoon {
    fn open(&self) -> BoxFuture<'_, nexus_remote::Result<Opened>> {
        let n = self.tries.fetch_add(1, Ordering::SeqCst);
        let lasts = self.lasts;
        Box::pin(async move {
            if n > 0 {
                return Err("no route to host".to_string());
            }
            let (client, server) = tokio::io::duplex(16 * 1024);
            nexus_task::spawn(async move {
                let Ok(mut socket) = tokio_tungstenite::accept_async(server).await else {
                    return;
                };
                socket.next().await;
                let hello = json!({ "hello": { "version": "trace", "protocol": nexus_workbench::api::PROTOCOL,
                    "machine": "trace", "org": null, "features": [] } });
                if socket.send(Message::text(hello.to_string())).await.is_err() {
                    return;
                }
                // The host goes away: dropping the socket ends the stream.
                tokio::time::sleep(lasts).await;
            });
            Ok(Opened {
                stream: Box::new(client),
                token: "t".into(),
                version: None,
                keep: None,
                protects_running_version: false,
                sign_in: None,
            })
        })
    }
    fn update(&self) -> BoxFuture<'_, nexus_remote::Result<()>> {
        Box::pin(async { Ok(()) })
    }
}

#[tokio::test(start_paused = true)]
async fn a_connection_that_drops_soon_is_not_connected_while_it_waits() {
    let trace = Arc::new(Trace {
        start: Instant::now(),
        seen: Mutex::new(Vec::new()),
    });
    let link = Arc::new(DropsSoon {
        lasts: Duration::from_secs(5),
        tries: AtomicU32::new(0),
    });
    let remote = Remote::start(link.clone(), trace.clone(), Backoff::default());
    // The stream ends at 5 s; the first wait after it is 1 s.
    tokio::time::sleep(Duration::from_millis(5500)).await;
    let waiting = remote.status();
    let call = remote.call("host_status", json!(null)).await;
    remote.close();
    let seen = trace.seen.lock().expect("trace").clone();
    println!("TRACE drops_soon: {}", seen.join(" | "));
    assert_eq!(link.tries.load(Ordering::SeqCst), 1, "it tried again before 5.5 s");
    assert!(seen.iter().any(|s| s.ends_with("connected")), "it never connected");
    assert!(
        matches!(call, Err(CallError::NotSent(_))),
        "the connection is still in use: {call:?}"
    );
    assert!(
        matches!(waiting, Status::Unreachable { retry_in_secs: 1, .. }),
        "no connection: the status must say unreachable, retry in 1 s: {waiting:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn update_now_says_updating_after_it_drops_the_connection() {
    let trace = Arc::new(Trace {
        start: Instant::now(),
        seen: Mutex::new(Vec::new()),
    });
    let link = Arc::new(Scripted {
        fail: 0,
        error: "",
        tries: AtomicU32::new(0),
        update_takes: Duration::from_secs(10),
    });
    let remote = Remote::start(link.clone(), trace.clone(), Backoff::default());
    tokio::time::sleep(Duration::from_secs(2)).await;
    // "Update now" drops the connection at 2 s, and the update ends at 12 s.
    let updating = remote.clone();
    nexus_task::spawn(async move { updating.update().await });
    tokio::time::sleep(Duration::from_secs(5)).await;
    let during = remote.status();
    remote.close();
    let seen = trace.seen.lock().expect("trace").clone();
    println!("TRACE update_now: {}", seen.join(" | "));
    assert_eq!(during, Status::Updating, "the update is still in progress");
}

#[tokio::test(start_paused = true)]
async fn an_error_that_does_not_heal_stops_after_one_try() {
    let (tries, seen) = scenario(
        "not_healing",
        u32::MAX,
        "The Nexus host 0.9.0 has no Linux riscv64 build.",
    )
    .await;
    assert_eq!(tries, 1);
    assert!(seen.last().is_some_and(|s| s.ends_with("unreachable(retry_in=0)")));
}
