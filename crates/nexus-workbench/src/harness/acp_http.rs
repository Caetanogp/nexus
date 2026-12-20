//! Probes ACP HTTP support without opening an agent session.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::sync::OnceCell;

use crate::acp::AppHttpProbe;
use crate::process::Spawn;

pub(super) fn probe_spawn(spawn: &Spawn) -> Spawn {
    let mut probe = spawn.clone();
    probe
        .env
        .retain(|key, _| !key.to_ascii_uppercase().starts_with("NEXUS_") && !crate::credential_env::stripped(key));
    probe
}

pub(crate) fn http_probe(result: &Value) -> AppHttpProbe {
    AppHttpProbe {
        supported: crate::acp::advertises_http(result),
        version: result
            .pointer("/agentInfo/version")
            .and_then(Value::as_str)
            .map(String::from),
        stale: Arc::default(),
    }
}

#[derive(Eq, Hash, PartialEq)]
struct Binary {
    path: PathBuf,
    modified: Option<SystemTime>,
    size: u64,
}

impl Binary {
    fn read(path: PathBuf) -> Option<Self> {
        let path = path.canonicalize().ok()?;
        let info = path.metadata().ok()?;
        info.is_file().then(|| Self {
            path,
            modified: info.modified().ok(),
            size: info.len(),
        })
    }
}

type Entry = Arc<OnceCell<AppHttpProbe>>;

#[derive(Default)]
pub(super) struct HttpCache(Mutex<HashMap<Binary, Entry>>);

impl HttpCache {
    pub(super) async fn check(&self, spawn: &Spawn, deadline: Duration) -> Option<AppHttpProbe> {
        let path = spawn.cwd.join(&spawn.program);
        let binary = nexus_task::spawn_blocking(move || Binary::read(path))
            .await
            .ok()
            .flatten();
        if let Some(binary) = binary {
            let entry = {
                let mut cache = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                let entry = cache.entry(binary).or_default();
                if entry.get().is_some_and(|probe| probe.stale.load(Ordering::Relaxed)) {
                    *entry = Arc::default();
                }
                entry.clone()
            };
            entry
                .get_or_try_init(|| async { probe_http(spawn, deadline).await.ok_or(()) })
                .await
                .ok()
                .cloned()
        } else {
            probe_http(spawn, deadline).await
        }
    }
}

/// A confirmed reply is shared by runs of this build. Failures leave the entry open for the next start.
pub(crate) async fn check_http(spawn: &Spawn) -> Option<AppHttpProbe> {
    static CACHE: LazyLock<HttpCache> = LazyLock::new(HttpCache::default);
    CACHE.check(spawn, Duration::from_secs(10)).await
}

/// This process never opens an ACP session. Only successful initialize replies are conclusive.
async fn probe_http(spawn: &Spawn, deadline: Duration) -> Option<AppHttpProbe> {
    let mut child = crate::process::spawn(spawn).ok()?;
    let pid = child.id();
    let probe = async {
        let (Some(mut input), Some(output), Some(mut errors)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return None;
        };
        let request =
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": crate::acp::initialize_params()});
        let hello = async {
            if input.write_all(format!("{request}\n").as_bytes()).await.is_err() {
                return None;
            }
            let mut lines = crate::lines::Lines::new(BufReader::new(output), 256 * 1024, "ACP HTTP probe");
            let mut line = Vec::new();
            while matches!(lines.next(&mut line).await, Ok(n) if n > 0) {
                if let Ok(reply) = serde_json::from_slice::<Value>(&line)
                    && reply["id"] == 1
                {
                    return reply.get("result").filter(|result| result.is_object()).map(http_probe);
                }
                line.clear();
            }
            None
        };
        let drain = async {
            let _ = tokio::io::copy(&mut errors, &mut tokio::io::sink()).await;
            std::future::pending::<()>().await;
        };
        tokio::select! {
            supported = hello => supported,
            () = drain => None,
        }
    };
    let supported = tokio::time::timeout(deadline, probe).await.ok().flatten();
    crate::process::kill(pid);
    let _ = child.wait().await;
    supported
}
