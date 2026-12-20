//! How a machine's connection retries, under paused time: each scenario prints its statuses with the second they
//! arrived, and counts the tries in a fixed window. Only the public API is used, so the same file runs on any commit.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use futures::{SinkExt, StreamExt};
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
struct Scripted {
    fail: u32,
    error: &'static str,
    tries: AtomicU32,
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
        Box::pin(async { Ok(()) })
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
