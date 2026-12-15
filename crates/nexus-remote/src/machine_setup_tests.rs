//! A silent update never stops a host while the machine's own setup runs. The host clones and runs the project's setup
//! script with no session open, so its session list is empty, yet stopping it then would cut the setup off.

use std::sync::atomic::AtomicU32;

use futures::{SinkExt as _, StreamExt as _};
use tokio_tungstenite::tungstenite::Message;

use super::*;

/// A host one version behind this app's, whose machine setup is in `setup` (`None`: a host with no `wb_cloud_setup`).
struct Behind {
    setup: Option<&'static str>,
    updates: AtomicU32,
}

impl Link for Behind {
    fn open(&self) -> BoxFuture<'_, Result<Opened>> {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let setup = self.setup;
        tokio::spawn(async move {
            let Ok(mut ws) = tokio_tungstenite::accept_async(theirs).await else {
                return;
            };
            let _ = ws.next().await;
            let hello =
                json!({ "hello": { "version": "0.9.0", "protocol": PROTOCOL, "machine": "cloud", "org": null } });
            let _ = ws.send(Message::text(hello.to_string())).await;
            while let Some(Ok(Message::Text(text))) = ws.next().await {
                let request: Value = serde_json::from_str(&text).unwrap_or_default();
                let id = request["id"].clone();
                let answer = match (request["call"].as_str(), setup) {
                    (Some("host_status"), _) => json!({ "id": id, "ok": { "sessions": [] } }),
                    (Some("wb_cloud_setup"), Some(state)) => json!({ "id": id, "ok": { "state": state } }),
                    (Some("wb_cloud_setup"), None) => json!({ "id": id, "error": "unknown call wb_cloud_setup" }),
                    _ => json!({ "id": id, "ok": null }),
                };
                let _ = ws.send(Message::text(answer.to_string())).await;
            }
        });
        Box::pin(async move {
            Ok(Opened {
                stream: Box::new(ours),
                token: "t".into(),
                version: Some("0.10.0".into()),
                protects_running_version: false,
                keep: None,
                sign_in: None,
            })
        })
    }

    fn update(&self) -> BoxFuture<'_, Result<()>> {
        self.updates.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }
}

struct Quiet;

impl Sink for Quiet {
    fn push(&self, _: &Pushed) {}
    fn status(&self, _: &Status) {}
}

/// Connects to a host whose setup is in `setup`; answers how many silent updates it got before it settled.
async fn updates(setup: Option<&'static str>) -> u32 {
    let link = Arc::new(Behind {
        setup,
        updates: AtomicU32::new(0),
    });
    let backoff = Backoff {
        first: Duration::from_millis(5),
        max: Duration::from_millis(5),
        healthy: Duration::from_secs(60),
    };
    let remote = Remote::start(link.clone(), Arc::new(Quiet), backoff);
    tokio::time::timeout(Duration::from_secs(10), async {
        while !matches!(remote.status(), Status::Connected { .. }) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("connected");
    remote.close();
    link.updates.load(Ordering::SeqCst)
}

#[tokio::test]
async fn a_host_that_runs_the_machines_setup_is_not_updated() {
    for running in ["cloning", "setup"] {
        assert_eq!(updates(Some(running)).await, 0, "updated while the setup was {running}");
    }
}

#[tokio::test]
async fn an_idle_host_is_updated_once_its_setup_is_over() {
    for over in ["idle", "ready", "failed"] {
        assert_eq!(updates(Some(over)).await, 1, "{over}");
    }
    assert_eq!(updates(None).await, 1, "a host with no machine setup");
}
