//! What session sync sends Gateway while three sessions keep writing, with Phone control on: the real loops
//! (`run_session_sync`) against a stand-in Gateway that counts each route. However busy the sessions are, the device
//! list is read a few times a minute, and each session whose agent is in a turn uploads once every `UPLOAD_GAP`.
//! `NEXUS_SYNC_LOAD_SECONDS=60 cargo test -p nexus-workbench --lib load_tests -- --nocapture` prints a minute's counts.
use super::*;
use crate::event::WbEvent;
use crate::store::Store;
use crate::{Config, Emit, Host, Launch, LaunchRequest, ProcessEnd};
use bytes::Bytes;
use futures::StreamExt as _;
use http_body_util::{BodyExt, Full, StreamBody, combinators::BoxBody};
use hyper::body::{Frame, Incoming};
use hyper::{Request, Response, server::conn::http1, service::service_fn};
use hyper_util::rt::TokioIo;
use nexus_client::ClientOptions;
use std::collections::{BTreeMap, HashMap};
use std::convert::Infallible;
use std::sync::Mutex;
use std::time::Duration;

/// The sessions that keep writing.
const SESSIONS: usize = 3;
/// How often each writes an event: a busy agent.
const WRITES: Duration = Duration::from_secs(1);

type Body = BoxBody<Bytes, Infallible>;

/// A Gateway that vouches for this laptop, takes each thread's keys and events, and counts each request by route.
#[derive(Default)]
struct Stand {
    devices: Mutex<Value>,
    /// Each thread's highest stored event number.
    last: Mutex<HashMap<String, u64>>,
    routes: Mutex<BTreeMap<String, usize>>,
}

/// `path`'s route: a thread id or a device id is a placeholder.
fn route(method: &str, path: &str) -> String {
    let parts: Vec<&str> = path
        .split('/')
        .map(|part| match part {
            _ if uuid::Uuid::try_parse(part).is_ok() => "{id}",
            _ if part.starts_with("dev_") => "{device}",
            _ => part,
        })
        .collect();
    format!("{method} {}", parts.join("/"))
}

fn json_body(status: u16, answer: Value) -> Response<Body> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(answer.to_string())).boxed())
        .expect("response")
}

impl Stand {
    async fn answer(&self, request: Request<Incoming>) -> Response<Body> {
        let method = request.method().as_str().to_string();
        let path = request.uri().path().to_string();
        *self
            .routes
            .lock()
            .expect("routes")
            .entry(route(&method, &path))
            .or_default() += 1;
        if path == "/v1/computers/stream" {
            // The live command stream: open and quiet, as Gateway's is between commands.
            let open = futures::stream::once(async { Ok(Frame::data(Bytes::from_static(b": open\n\n"))) })
                .chain(futures::stream::pending());
            return Response::builder()
                .header("content-type", "text/event-stream")
                .body(BodyExt::boxed(StreamBody::new(open)))
                .expect("stream");
        }
        let body = request.into_body().collect().await.map(|body| body.to_bytes());
        let sent: Value = serde_json::from_slice(&body.unwrap_or_default()).unwrap_or(Value::Null);
        let thread = path
            .strip_prefix("/v1/threads/")
            .and_then(|rest| rest.split('/').next())
            .unwrap_or_default()
            .to_string();
        let not_found = (404, json!({ "code": "not_found" }));
        let (status, answer) = match (method.as_str(), path.as_str()) {
            ("GET", "/v1/auth/whoami") => (200, json!({ "kind": "person", "userId": "ada", "tenantId": "acme" })),
            ("GET", "/v1/devices") => (200, self.devices.lock().expect("devices").clone()),
            ("GET", "/v1/orgs/settings") => (200, json!({ "sessionContent": "user" })),
            ("GET", "/v1/threads") => (200, json!({ "threads": [], "nextBefore": null })),
            ("GET", path) if path.ends_with("/code-commands") => (200, json!({ "commands": [] })),
            ("PUT", path) if path.ends_with("/control") => (200, json!({ "serverTime": crate::now_ms() })),
            ("PUT", path) if path.ends_with("/keys") => (200, json!({})),
            ("POST", path) if path.ends_with("/events") => {
                let seqs = sent["events"].as_array().into_iter().flatten();
                let Some(through) = seqs.filter_map(|event| event["seq"].as_u64()).max() else {
                    return json_body(400, json!({ "code": "invalid" }));
                };
                self.last.lock().expect("last").insert(thread, through);
                (200, json!({ "lastSeq": through }))
            }
            ("GET", path) if path == format!("/v1/threads/{thread}") => {
                match self.last.lock().expect("last").get(&thread) {
                    Some(through) => (200, json!({ "lastSeq": through, "private": true })),
                    None => not_found,
                }
            }
            _ => not_found,
        };
        json_body(status, answer)
    }
}

struct LoadHost(Arc<GatewayBackend>);

impl Host for LoadHost {
    fn session_sync(&self) -> Option<Arc<dyn super::super::Backend>> {
        Some(self.0.clone())
    }
    fn launch(&self, _: LaunchRequest) -> BoxFuture<'static, crate::Result<Launch>> {
        Box::pin(async { Err("no process".into()) })
    }
    fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        Box::pin(async { true })
    }
    fn price(&self, _: &str, _: &crate::event::Usage) -> Option<f64> {
        None
    }
    fn top_price(&self, _: &crate::event::Usage) -> Option<f64> {
        None
    }
    fn emit(&self, _: Emit) {}
}

async fn serve(stand: Arc<Stand>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("listener");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    let server = nexus_task::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let stand = stand.clone();
            nexus_task::spawn(async move {
                let service = service_fn(move |request| {
                    let stand = stand.clone();
                    async move { Ok::<_, Infallible>(stand.answer(request).await) }
                });
                let _ = http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), service)
                    .await;
            });
        }
    });
    (url, server)
}

/// Three sessions whose agents are in a turn, synced by the real loops against `stand`, with Phone control on.
struct Load {
    stand: Arc<Stand>,
    wb: crate::Workbench,
    sessions: Vec<String>,
    root: std::path::PathBuf,
    server: tokio::task::JoinHandle<()>,
    stop: tokio::sync::watch::Sender<bool>,
    running: tokio::task::JoinHandle<()>,
}

impl Load {
    async fn start() -> Load {
        let laptop = DeviceKey::generate();
        let stand = Arc::new(Stand::default());
        *stand.devices.lock().expect("devices") = json!({ "trust": "gateway", "devices": [{
            "id": "dev_laptop", "kind": "device", "state": "trusted",
            "encryptionKey": e2e::b64u(&laptop.encryption_key()), "signingKey": e2e::b64u(&laptop.signing_key()),
            "approvedBy": null, "approvalSignature": null, "approvedAt": "2026-11-26T00:00:00Z",
        }] });
        let (url, server) = serve(stand.clone()).await;
        let root = std::env::temp_dir().join(format!("nexus-sync-load-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("folder");
        let keys = Arc::new(KeyStore::open(&root.join("keys.sqlite3")).expect("keys"));
        keys.trust_gateway(&crate::session_sync::approver::owner(&url, "ada"))
            .expect("opted in");
        let scope = format!("{url}|acme");
        let backend = Arc::new(
            GatewayBackend::connect(Client::new(ClientOptions::new(&url)), scope.clone(), laptop, keys, true)
                .await
                .expect("backend"),
        );
        let wb = crate::Workbench::new(
            Store::open(&root.join("workbench.sqlite3")).expect("store"),
            Arc::new(LoadHost(backend.clone())),
            Config {
                scope: scope.clone(),
                shell: crate::process::Shell::sh(),
                ..Config::default()
            },
        )
        .expect("workbench");
        wb.store()
            .set_control_enabled(backend.identity(), true)
            .expect("Phone control on");
        let sessions: Vec<String> = (0..SESSIONS).map(|n| format!("busy-{n}")).collect();
        for id in &sessions {
            let mut record = super::super::tests::record(id, &scope);
            record.summary.status = crate::event::ThreadStatus::Running;
            wb.store().insert_thread(&record).expect("thread");
            wb.register_session_sync(id, Some(backend.identity()));
        }
        stand.routes.lock().expect("routes").clear();
        let (stop, stopped) = tokio::sync::watch::channel(false);
        let running = {
            let wb = wb.clone();
            nexus_task::spawn(async move { wb.run_session_sync(stopped).await })
        };
        Load {
            stand,
            wb,
            sessions,
            root,
            server,
            stop,
            running,
        }
    }

    /// Writes an event in `id`.
    fn write(&self, id: &str, text: String) {
        let event = WbEvent::User {
            text,
            images: vec![],
            from: None,
            inbox_ids: vec![],
        };
        self.wb.store().append(id, crate::now_ms(), &event).expect("event");
    }

    /// The events Gateway stored, in all.
    fn stored_events(&self) -> u64 {
        self.stand
            .last
            .lock()
            .expect("last")
            .values()
            .map(|last| last + 1)
            .sum()
    }

    fn end(self) -> BTreeMap<String, usize> {
        let _ = self.stop.send(true);
        self.running.abort();
        self.server.abort();
        let _ = std::fs::remove_dir_all(&self.root);
        self.stand.routes.lock().expect("routes").clone()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn busy_sessions_read_the_device_list_a_few_times_a_minute() {
    let seconds: u64 = std::env::var("NEXUS_SYNC_LOAD_SECONDS")
        .ok()
        .and_then(|seconds| seconds.parse().ok())
        .unwrap_or(8);
    let load = Load::start().await;
    let started = tokio::time::Instant::now();
    let mut writes = tokio::time::interval(WRITES);
    let mut written = 0;
    while started.elapsed() < Duration::from_secs(seconds) {
        writes.tick().await;
        for id in &load.sessions {
            load.write(id, format!("step {written}"));
        }
        written += 1;
    }
    let stored = load.stored_events();
    let routes = load.end();
    let minutes = seconds as f64 / 60.0;
    println!("{SESSIONS} sessions, an event each every {WRITES:?}, for {seconds} s:");
    for (route, count) in &routes {
        println!("{:7.1}/min  {count:5}  {route}", *count as f64 / minutes);
    }
    println!("events stored: {stored} of {}", written * SESSIONS);
    assert!(stored > 0, "the sessions synced");
    // One read of the device list stands DIRECTORY_FRESH for every upload, command pass and presence.
    let devices = routes.get("GET /v1/devices").copied().unwrap_or_default() as u64;
    let most = seconds.div_ceil(DIRECTORY_FRESH.as_secs()) + 1;
    assert!(devices <= most, "{devices} reads of the device list in {seconds} s");
    // Each session's events go in one batch every UPLOAD_GAP, not one each.
    let batches = routes.get("POST /v1/threads/{id}/events").copied().unwrap_or_default() as u64;
    let most = SESSIONS as u64 * (seconds.div_ceil(crate::session_sync::UPLOAD_GAP.as_secs()) + 1);
    assert!(batches <= most, "{batches} uploads in {seconds} s");
}

/// The gap holds a session only while its agent is in a turn. Once the agent stops (a turn's end, an approval, a
/// question), its last events go up on the next pass: the person may be waiting for them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_session_whose_agent_stops_uploads_at_once() {
    let load = Load::start().await;
    let id = load.sessions[0].clone();
    load.write(&id, "first".into());
    let first = tokio::time::Instant::now();
    while load.stored_events() == 0 {
        assert!(
            first.elapsed() < Duration::from_secs(5),
            "the first event goes up at once"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let through = load.stored_events();
    load.write(&id, "mid-turn".into());
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(load.stored_events(), through, "an agent in a turn waits UPLOAD_GAP");
    load.wb
        .set_status(&id, crate::event::ThreadStatus::Approval)
        .expect("the agent asks");
    load.write(&id, "may I?".into());
    let asked = tokio::time::Instant::now();
    while load.stored_events() == through {
        assert!(
            asked.elapsed() < Duration::from_secs(2),
            "the question goes up within a pass"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    load.end();
}
