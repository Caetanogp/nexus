//! A dropped connection publishes its retry only over `Connected`. A status that update, hold or close set in the
//! meantime stays.

use futures::{SinkExt as _, StreamExt as _};
use tokio_tungstenite::tungstenite::Message;

use super::*;

/// Opens a stream to a host that says hello and ends the stream after `lasts`. "Update now" takes 10 s.
struct DropsAfter {
    lasts: Duration,
}

impl Link for DropsAfter {
    fn open(&self) -> BoxFuture<'_, Result<Opened>> {
        let (ours, theirs) = tokio::io::duplex(16 * 1024);
        let lasts = self.lasts;
        nexus_task::spawn(async move {
            let Ok(mut socket) = tokio_tungstenite::accept_async(theirs).await else {
                return;
            };
            socket.next().await;
            let hello = json!({ "hello": { "version": "drop", "protocol": nexus_workbench::api::PROTOCOL,
                "machine": "drop", "org": null, "features": [] } });
            if socket.send(Message::text(hello.to_string())).await.is_err() {
                return;
            }
            // The host goes away: dropping the socket ends the stream.
            tokio::time::sleep(lasts).await;
        });
        Box::pin(async move {
            Ok(Opened {
                stream: Box::new(ours),
                token: "t".into(),
                version: None,
                keep: None,
                protects_running_version: false,
                sign_in: None,
            })
        })
    }

    fn update(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async {
            tokio::time::sleep(Duration::from_secs(10)).await;
            Ok(())
        })
    }
}

/// Keeps each status the remote publishes.
struct Statuses(Mutex<Vec<Status>>);

impl Sink for Statuses {
    fn retire_draft(&self, _thread: &str, _target: DraftTarget<'_>) {}

    fn push(&self, _: &Pushed) {}
    fn status(&self, status: &Status) {
        if let Ok(mut seen) = self.0.lock() {
            seen.push(status.clone());
        }
    }
}

impl Statuses {
    /// Whether an `Unreachable` arrived after `Updating`.
    fn unreachable_after_updating(&self) -> bool {
        let seen = self.0.lock().map(|seen| seen.clone()).unwrap_or_default();
        seen.iter()
            .skip_while(|status| **status != Status::Updating)
            .any(|status| matches!(status, Status::Unreachable { .. }))
    }
}

async fn settle() {
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
}

/// The stream ends at 5 s. `run` stops at the gate before it publishes the retry. "Update now" starts in that gap.
#[tokio::test(start_paused = true)]
async fn an_update_between_a_drop_and_its_retry_keeps_updating() {
    let sink = Arc::new(Statuses(Mutex::new(Vec::new())));
    let link = Arc::new(DropsAfter {
        lasts: Duration::from_secs(5),
    });
    let remote = Remote::start(link, sink.clone(), Backoff::default());
    settle().await;
    assert!(
        matches!(remote.status(), Status::Connected { .. }),
        "{:?}",
        remote.status()
    );
    let gate = remote.inner.drop_gate.lock().await;
    tokio::time::sleep(Duration::from_millis(5500)).await;
    settle().await;
    let updating = remote.clone();
    nexus_task::spawn(async move { updating.update().await });
    settle().await;
    drop(gate);
    settle().await;
    let status = remote.status();
    let lost = sink.unreachable_after_updating();
    remote.close();
    assert_eq!(status, Status::Updating, "the update is still in progress");
    assert!(!lost, "the retry replaced Updating");
}

/// A saved server (manual retry): "Update now" drops the connection, and the drop does not replace `Updating`.
#[tokio::test(start_paused = true)]
async fn a_saved_server_keeps_updating_when_update_now_drops_its_connection() {
    let sink = Arc::new(Statuses(Mutex::new(Vec::new())));
    let link = Arc::new(DropsAfter {
        lasts: Duration::from_secs(600),
    });
    let remote = Remote::start_manual(link, sink.clone(), Backoff::default());
    settle().await;
    assert!(
        matches!(remote.status(), Status::Connected { .. }),
        "{:?}",
        remote.status()
    );
    let updating = remote.clone();
    nexus_task::spawn(async move { updating.update().await });
    settle().await;
    let status = remote.status();
    let lost = sink.unreachable_after_updating();
    remote.close();
    assert_eq!(status, Status::Updating, "the update is still in progress");
    assert!(!lost, "the drop replaced Updating");
}
