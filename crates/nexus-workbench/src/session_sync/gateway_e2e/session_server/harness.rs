//! The parts the session server's end-to-end test stands on: two Gateway copies behind one address, the phone's
//! process, the hooks that prepare and read Gateway's own tables, and signed reads as one of the person's devices.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nexus_client::e2e::DeviceKey;
use nexus_client::{Client, ClientOptions};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

use super::super::Gateway;

/// What the test needs from the machine it runs on; `None` (the test skips) when one is missing.
pub(super) struct Setup {
    pub(super) gateway: String,
    /// Gateway as it ships for now, refusing every organization; `None` records its case as not run.
    pub(super) refusing: Option<String>,
    pub(super) database: String,
    /// Prepares Gateway's own tables for a schema: run once the first copy migrated its own.
    pub(super) prepare: String,
    /// Reads what Gateway stores for an organization: `{"sessions": [id], "rows": n, "keys": [version]}`.
    pub(super) probe: String,
}

impl Setup {
    pub(super) fn from_env() -> Option<Setup> {
        let read = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        let (Some(gateway), Some(database), Some(prepare), Some(probe)) = (
            read("NEXUS_SYNC_E2E_GATEWAY"),
            read("TEST_DATABASE_URL"),
            read("NEXUS_SESSION_SERVER_E2E_PREPARE"),
            read("NEXUS_SESSION_SERVER_E2E_PROBE"),
        ) else {
            eprintln!(
                "skipped: set NEXUS_SYNC_E2E_GATEWAY, TEST_DATABASE_URL, NEXUS_SESSION_SERVER_E2E_PREPARE and \
                 NEXUS_SESSION_SERVER_E2E_PROBE to run the session server end-to-end test"
            );
            return None;
        };
        Some(Setup {
            gateway,
            refusing: read("NEXUS_SESSION_SERVER_E2E_REFUSING_GATEWAY"),
            database,
            prepare,
            probe,
        })
    }

    fn hook(&self, program: &str, schema: &str, args: &[&str]) -> String {
        let out = crate::process::command(program)
            .args(args)
            .env("DATABASE_URL", &self.database)
            .env("NEXUS_DB_SCHEMA", schema)
            .output()
            .unwrap_or_else(|error| panic!("run {program}: {error}"));
        assert!(
            out.status.success(),
            "{program} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    pub(super) fn prepare(&self, schema: &str) {
        self.hook(&self.prepare, schema, &[]);
    }

    /// What Gateway stores for `tenant` now.
    pub(super) fn probe(&self, schema: &str, tenant: &str) -> Stored {
        let text = self.hook(&self.probe, schema, &[tenant]);
        serde_json::from_str(text.trim()).unwrap_or_else(|error| panic!("probe answered {text:?}: {error}"))
    }
}

#[derive(Debug, serde::Deserialize)]
pub(super) struct Stored {
    pub(super) sessions: Vec<String>,
    pub(super) rows: i64,
    pub(super) keys: Vec<i64>,
}

/// A free port on 127.0.0.1.
pub(super) async fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a free port")
        .local_addr()
        .expect("address")
        .port()
}

/// A Gateway copy of `bin` on `schema` at `port`, naming the router's address as its own. Not started.
pub(super) fn copy(bin: &str, setup: &Setup, schema: &str, public: &str, port: u16) -> Gateway {
    Gateway {
        bin: bin.to_string(),
        database: setup.database.clone(),
        schema: schema.to_string(),
        port,
        child: None,
        env: vec![
            ("NEXUS_PUBLIC_URL".into(), public.to_string()),
            ("NEXUS_COPY_ADDRESS".into(), format!("127.0.0.1:{port}")),
        ],
    }
}

/// Two Gateway copies on one schema, each at its own port and both naming the router's address as theirs.
pub(super) async fn copies(setup: &Setup, schema: &str, public: &str, ports: (u16, u16)) -> (Gateway, Gateway) {
    let mut a = copy(&setup.gateway, setup, schema, public, ports.0);
    a.start().await;
    setup.prepare(schema);
    let mut b = copy(&setup.gateway, setup, schema, public, ports.1);
    b.start().await;
    (a, b)
}

/// One address for two Gateway copies, as a load balancer: a computer's `serve` socket goes to copy A and everything
/// else to copy B. Down, it cuts the `serve` sockets and refuses new ones, as a computer that went offline.
pub(super) struct Router {
    port: u16,
    serve_down: Arc<AtomicBool>,
    serve_links: Arc<Mutex<Vec<JoinHandle<()>>>>,
    /// `serve` sockets open now.
    serving: Arc<AtomicUsize>,
    /// Another copy's port that takes every request, or 0.
    everything_to: Arc<AtomicU16>,
    /// The other open connections. A client keeps one alive between requests, and the copy is picked per connection.
    others: Arc<Mutex<Vec<JoinHandle<()>>>>,
}

impl Router {
    pub(super) async fn start(a: u16, b: u16) -> Router {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("address").port();
        let router = Router {
            port,
            serve_down: Arc::default(),
            serve_links: Arc::default(),
            serving: Arc::default(),
            everything_to: Arc::default(),
            others: Arc::default(),
        };
        let routes = Routes {
            copies: (a, b),
            down: router.serve_down.clone(),
            links: router.serve_links.clone(),
            serving: router.serving.clone(),
            everything_to: router.everything_to.clone(),
            others: router.others.clone(),
        };
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let routes = routes.clone();
                tokio::spawn(async move { route(client, routes).await });
            }
        });
        router
    }

    /// Sends every request to the copy at `port` (`None`: back to copies A and B). Every open connection is cut, so
    /// each client connects again to the copy that takes it.
    pub(super) fn send_everything_to(&self, port: Option<u16>) {
        self.everything_to.store(port.unwrap_or(0), Ordering::SeqCst);
        for link in self.serve_links.lock().expect("links").drain(..) {
            link.abort();
        }
        for link in self.others.lock().expect("links").drain(..) {
            link.abort();
        }
        self.serving.store(0, Ordering::SeqCst);
    }

    pub(super) fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub(super) fn set_serve_down(&self, down: bool) {
        self.serve_down.store(down, Ordering::SeqCst);
        if down {
            for link in self.serve_links.lock().expect("links").drain(..) {
                link.abort();
            }
            self.serving.store(0, Ordering::SeqCst);
        }
    }

    pub(super) fn serving(&self) -> usize {
        self.serving.load(Ordering::SeqCst)
    }
}

/// What `route` reads to pick a copy, shared with the `Router`.
#[derive(Clone)]
struct Routes {
    copies: (u16, u16),
    down: Arc<AtomicBool>,
    links: Arc<Mutex<Vec<JoinHandle<()>>>>,
    serving: Arc<AtomicUsize>,
    everything_to: Arc<AtomicU16>,
    others: Arc<Mutex<Vec<JoinHandle<()>>>>,
}

async fn route(mut client: TcpStream, routes: Routes) {
    let Routes {
        copies: (a, b),
        down,
        links,
        serving,
        everything_to,
        others,
    } = routes;
    // The request line decides the copy: it comes in the first segment.
    let mut head = [0u8; 2048];
    let mut seen = 0;
    for _ in 0..200 {
        seen = client.peek(&mut head).await.unwrap_or(0);
        if seen == 0 || head[..seen].windows(2).any(|pair| pair == b"\r\n") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let line = String::from_utf8_lossy(&head[..seen]);
    let path = line.split(' ').nth(1).unwrap_or_default();
    let serve = path.split('?').next().unwrap_or_default().ends_with("/serve");
    if serve && down.load(Ordering::SeqCst) {
        return;
    }
    let to = match everything_to.load(Ordering::SeqCst) {
        0 if serve => a,
        0 => b,
        other => other,
    };
    let Ok(mut server) = TcpStream::connect(("127.0.0.1", to)).await else {
        return;
    };
    if !serve {
        let link = tokio::spawn(async move {
            let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
        });
        let mut others = others.lock().expect("links");
        others.retain(|link| !link.is_finished());
        others.push(link);
        return;
    }
    serving.fetch_add(1, Ordering::SeqCst);
    let count = serving.clone();
    let link = tokio::spawn(async move {
        let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
        let _ = count.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
    });
    links.lock().expect("links").push(link);
}

/// The phone: the app's own code under vitest (`apps/mobile/src/session-server.e2e.test.ts`), steered over HTTP.
pub(super) struct Phone {
    child: tokio::process::Child,
    client: Client,
}

impl Phone {
    pub(super) async fn start(folder: &Path) -> Phone {
        let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let vitest = repository.join("node_modules/.bin/vitest");
        assert!(vitest.exists(), "run npm ci at the repository root first");
        std::fs::create_dir_all(folder).expect("phone folder");
        let child = crate::process::async_command(vitest)
            .args(["run", "apps/mobile/src/session-server.e2e.test.ts"])
            .current_dir(&repository)
            .env("NEXUS_SESSION_SERVER_E2E_PHONE", folder)
            .kill_on_drop(true)
            .spawn()
            .expect("start the phone");
        let port_file = folder.join("phone.port");
        let mut child = child;
        for _ in 0..1200 {
            if let Ok(Some(status)) = child.try_wait() {
                panic!("the phone exited before it was ready: {status}");
            }
            if let Ok(port) = std::fs::read_to_string(&port_file)
                && let Ok(port) = port.trim().parse::<u16>()
            {
                let client = Client::new(ClientOptions {
                    timeout: Duration::from_secs(240),
                    retry: false,
                    ..ClientOptions::new(&format!("http://127.0.0.1:{port}"))
                });
                return Phone { child, client };
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the phone did not start in two minutes");
    }

    /// Runs `op` on the phone with `input`'s fields.
    pub(super) async fn op(&self, op: &str, input: Value) -> Value {
        let mut body = input;
        if body.is_null() {
            body = json!({});
        }
        body["op"] = json!(op);
        self.client
            .post("/", body)
            .await
            .unwrap_or_else(|error| panic!("phone {op}: {error}"))
    }

    pub(super) async fn finish(mut self) {
        let _ = self.client.post("/", json!({"op": "done"})).await;
        let _ = tokio::time::timeout(Duration::from_secs(30), self.child.wait()).await;
    }
}

/// The session server's proof headers for `device` signed with `key`, as every client sends them.
pub(super) fn proof(origin: &str, role: &str, computer: &str, device: &str, key: &DeviceKey) -> Vec<(String, String)> {
    use base64::Engine as _;
    let issued_at = nexus_link::auth::rfc3339(crate::now_ms());
    let message = format!("nexus-session-server-v1\n{role}\n{origin}\n{computer}\n{device}\n{issued_at}");
    vec![
        ("x-nexus-device-id".into(), device.to_string()),
        ("x-nexus-link-issued-at".into(), issued_at),
        (
            "x-nexus-link-proof".into(),
            base64::engine::general_purpose::STANDARD.encode(key.sign(&message)),
        ),
    ]
}

/// The person's client with `device`'s proof for `role`.
pub(super) fn signed(base: &str, api_key: &str, role: &str, device: &str, key: &DeviceKey) -> Client {
    Client::new(ClientOptions {
        api_key: Some(api_key.to_string()),
        headers: proof(base, role, "", device, key),
        retry: false,
        ..ClientOptions::new(base)
    })
}

/// The status and code of a refusal; `(200, "")` for an answer.
pub(super) fn outcome(answer: &nexus_client::Result<Value>) -> (u16, String) {
    match answer {
        Ok(_) => (200, String::new()),
        Err(nexus_client::Error::Core(error)) => (error.status, error.code.clone().unwrap_or_default()),
        Err(error) => (0, error.to_string()),
    }
}

/// Waits up to `seconds` for `check` to give a value.
pub(super) async fn within<T, F: std::future::Future<Output = Option<T>>>(
    seconds: u64,
    mut check: impl FnMut() -> F,
) -> Option<T> {
    let end = tokio::time::Instant::now() + Duration::from_secs(seconds);
    loop {
        if let Some(value) = check().await {
            return Some(value);
        }
        if tokio::time::Instant::now() >= end {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The contract's failures, kept so one run reports every case, each under the name of what it checks.
#[derive(Default)]
pub(super) struct Findings(Mutex<Vec<String>>);

impl Findings {
    pub(super) fn check(&self, ok: bool, case: &str, detail: impl std::fmt::Display) {
        if ok {
            eprintln!("session server e2e: ok: {case}");
        } else {
            eprintln!("session server e2e: FAILED: {case}: {detail}");
            self.0.lock().expect("findings").push(format!("{case}: {detail}"));
        }
    }

    pub(super) fn assert_none(&self) {
        let failed = self.0.lock().expect("findings");
        assert!(
            failed.is_empty(),
            "{} cases failed:\n{}",
            failed.len(),
            failed.join("\n")
        );
    }
}
