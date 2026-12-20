use std::sync::Mutex;

use futures::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

use super::*;

/// A computer that dials `gateway` and passes what Gateway sends to the test.
struct Fake {
    gateway: String,
    states: Mutex<Vec<State>>,
    seen: mpsc::UnboundedSender<Down>,
    /// How many times the computer recorded the person's yes with Gateway.
    consents: std::sync::atomic::AtomicUsize,
}

impl Computer for Fake {
    fn target(&self) -> Option<Target> {
        Some(Target {
            gateway: self.gateway.clone(),
            computer_id: "c1".into(),
            device_id: "dev_mac".into(),
            token: "nx_token".into(),
            client: "test/1".into(),
        })
    }
    fn now_ms(&self) -> i64 {
        1_764_842_400_000
    }
    fn sign(&self, _message: &str) -> [u8; 64] {
        [7; 64]
    }
    fn state(&self, state: State) {
        self.states.lock().expect("states").push(state);
    }
    fn consent(&self) -> BoxFuture<'static, bool> {
        self.consents.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Box::pin(async { true })
    }
    fn serve(&self, mut link: Link) -> BoxFuture<'static, ()> {
        let seen = self.seen.clone();
        Box::pin(async move {
            let _ = link
                .outbox
                .send(Up::Bye {
                    reason: "hello-from-test".into(),
                })
                .await;
            while let Some(down) = link.inbox.recv().await {
                let _ = seen.send(down);
            }
        })
    }
}

fn waits() -> Waits {
    Waits {
        first: Duration::from_millis(10),
        max: Duration::from_millis(20),
        healthy: Duration::from_secs(60),
        refused: Duration::from_secs(600),
        idle: Duration::from_millis(10),
    }
}

fn fake(address: std::net::SocketAddr) -> (Arc<Fake>, mpsc::UnboundedReceiver<Down>) {
    let (seen, inbox) = mpsc::unbounded_channel();
    let fake = Arc::new(Fake {
        gateway: format!("http://{address}"),
        states: Mutex::new(Vec::new()),
        seen,
        consents: Default::default(),
    });
    (fake, inbox)
}

/// Waits until the computer reports `state`.
async fn until(fake: &Fake, state: State) {
    for _ in 0..500 {
        if fake.states.lock().expect("states").contains(&state) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never {state:?}: {:?}", fake.states.lock().expect("states"));
}

/// A Gateway that answers every dial with `status` and the JSON `body`.
async fn refusing(status: &'static str, body: &'static str) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    nexus_task::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buffer = [0u8; 4096];
            let _ = stream.read(&mut buffer).await;
            let answer = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(answer.as_bytes()).await;
        }
    });
    address
}

fn dials(fake: &Fake) -> usize {
    fake.states
        .lock()
        .expect("states")
        .iter()
        .filter(|state| **state == State::Connecting)
        .count()
}

#[tokio::test]
async fn an_end_to_end_org_keeps_todays_path() {
    let (fake, _) = fake(refusing("409 Conflict", r#"{"error":{"code":"end_to_end_org"}}"#).await);
    let (stop, stopped) = watch::channel(false);
    let running = nexus_task::spawn(run(fake.clone(), stopped, waits()));
    until(&fake, State::Refused(END_TO_END_ORG.into())).await;
    stop.send(true).expect("stop");
    running.await.expect("run");
    assert_eq!(dials(&fake), 1, "no second dial before the long wait");
}

#[tokio::test]
async fn a_device_waiting_for_approval_is_refused_not_revoked() {
    let body = r#"{"error":{"code":"device_approval_required"}}"#;
    let (fake, _) = fake(refusing("409 Conflict", body).await);
    let (stop, stopped) = watch::channel(false);
    let running = nexus_task::spawn(run(fake.clone(), stopped, waits()));
    until(&fake, State::Refused(DEVICE_APPROVAL_REQUIRED.into())).await;
    stop.send(true).expect("stop");
    running.await.expect("run");
    assert_eq!(dials(&fake), 1, "no second dial before the long wait");
    assert!(
        !fake
            .states
            .lock()
            .expect("states")
            .contains(&State::Down("revoked".into()))
    );
}

#[test]
fn a_bye_for_a_device_waiting_for_approval_reads_as_refused_whatever_the_code() {
    for code in [Some(1008), Some(1000), None] {
        assert_eq!(
            closed(code, Some(DEVICE_APPROVAL_REQUIRED)),
            Ended::Refused(DEVICE_APPROVAL_REQUIRED),
            "{code:?}"
        );
    }
    assert_eq!(closed(Some(1008), None), Ended::Revoked);
}

#[tokio::test]
async fn a_gateway_without_the_route_never_gets_a_session() {
    let (fake, mut seen) = fake(refusing("404 Not Found", r#"{"error":{"code":"not_found"}}"#).await);
    let (stop, stopped) = watch::channel(false);
    let running = nexus_task::spawn(run(fake.clone(), stopped, waits()));
    until(&fake, State::Down("network".into())).await;
    stop.send(true).expect("stop");
    running.await.expect("run");
    assert_eq!(dials(&fake), 1, "dialled again only after the long wait");
    assert!(!fake.states.lock().expect("states").contains(&State::Up));
    assert!(seen.try_recv().is_err(), "the computer never served a socket");
}

#[tokio::test]
async fn an_unavailable_session_server_is_dialled_again_with_the_usual_waits() {
    let body = r#"{"error":{"code":"session_server_unavailable"}}"#;
    let (fake, _) = fake(refusing("503 Service Unavailable", body).await);
    let (stop, stopped) = watch::channel(false);
    let running = nexus_task::spawn(run(fake.clone(), stopped, waits()));
    until(&fake, State::Down("unavailable".into())).await;
    for _ in 0..500 {
        if dials(&fake) > 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    stop.send(true).expect("stop");
    running.await.expect("run");
    assert!(dials(&fake) > 1, "not today's path: dialled again soon");
    let refused = fake
        .states
        .lock()
        .expect("states")
        .iter()
        .any(|state| matches!(state, State::Refused(_)));
    assert!(!refused);
}

#[tokio::test]
async fn a_gateway_without_the_persons_yes_gets_it_and_is_dialled_once_more() {
    let body = r#"{"error":{"code":"remote_control_not_enabled"}}"#;
    let (fake, _) = fake(refusing("403 Forbidden", body).await);
    let (stop, stopped) = watch::channel(false);
    let running = nexus_task::spawn(run(fake.clone(), stopped, waits()));
    until(&fake, State::Down("not_enabled".into())).await;
    stop.send(true).expect("stop");
    running.await.expect("run");
    assert_eq!(
        fake.consents.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "recorded once"
    );
    assert_eq!(dials(&fake), 2, "dialled again once, then the long wait");
}

#[tokio::test]
// The upgrade callback's error type is tungstenite's own.
#[allow(clippy::result_large_err)]
async fn the_socket_answers_pings_passes_gateways_messages_and_gives_way_when_replaced() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    let (heard, mut from_computer) = mpsc::unbounded_channel::<String>();
    nexus_task::spawn(async move {
        let (stream, _) = listener.accept().await.expect("accept");
        let mut headers = None;
        let mut socket = tokio_tungstenite::accept_hdr_async(stream, |request: &Request, response: Response| {
            let header = |name: &str| {
                request
                    .headers()
                    .get(name)
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or_default()
                    .to_string()
            };
            headers = Some((
                request.uri().path().to_string(),
                header("x-nexus-link-proof"),
                header("x-nexus-serve"),
            ));
            Ok(response)
        })
        .await
        .expect("upgrade");
        let (path, proof, contract) = headers.expect("headers");
        let _ = heard.send(format!("{path} {proof} {contract}"));
        socket
            .send(Frame::text(r#"{"type":"ping","t":5}"#))
            .await
            .expect("ping");
        socket
            .send(Frame::text(r#"{"type":"watching","sessionId":"s1","viewers":2}"#))
            .await
            .expect("watching");
        for _ in 0..2 {
            if let Some(Ok(Frame::Text(text))) = socket.next().await {
                let _ = heard.send(text.to_string());
            }
        }
        socket
            .send(Frame::text(r#"{"type":"bye","reason":"replaced"}"#))
            .await
            .expect("bye");
        let _ = socket
            .send(Frame::Close(Some(CloseFrame {
                code: CloseCode::Normal,
                reason: "".into(),
            })))
            .await;
    });
    let (fake, mut inbox) = fake(address);
    let (stop, stopped) = watch::channel(false);
    let running = nexus_task::spawn(run(fake.clone(), stopped, waits()));

    let dial = from_computer.recv().await.expect("dial");
    assert_eq!(
        dial,
        format!("/v1/computers/c1/serve {} viewers-v1", auth::b64(&[7; 64])),
        "Gateway answers a dial without the contract as an end-to-end organization's"
    );
    let mut frames = vec![
        from_computer.recv().await.expect("first"),
        from_computer.recv().await.expect("second"),
    ];
    frames.sort();
    assert_eq!(
        frames,
        [
            r#"{"type":"bye","reason":"hello-from-test"}"#,
            r#"{"type":"pong","t":5}"#
        ]
    );
    assert_eq!(
        inbox.recv().await,
        Some(Down::Watching {
            session_id: "s1".into(),
            viewers: 2
        }),
        "the ping stays in the socket; the rest goes to the computer"
    );
    until(&fake, State::Down("replaced".into())).await;
    stop.send(true).expect("stop");
    running.await.expect("run");
    let dials = fake
        .states
        .lock()
        .expect("states")
        .iter()
        .filter(|state| **state == State::Connecting)
        .count();
    assert_eq!(dials, 1, "a replaced socket does not fight for the computer");
}

#[tokio::test]
// The upgrade callback's error type is tungstenite's own.
#[allow(clippy::result_large_err)]
async fn an_open_socket_closed_for_an_end_to_end_org_keeps_todays_path() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    nexus_task::spawn(async move {
        let (stream, _) = listener.accept().await.expect("accept");
        let mut socket = tokio_tungstenite::accept_async(stream).await.expect("upgrade");
        socket
            .send(Frame::text(r#"{"type":"bye","reason":"end_to_end_org"}"#))
            .await
            .expect("bye");
        let _ = socket
            .send(Frame::Close(Some(CloseFrame {
                code: CloseCode::Policy,
                reason: "".into(),
            })))
            .await;
        // Held open so a second dial would wait here, not fail.
        let _ = listener.accept().await;
    });
    let (fake, _) = fake(address);
    let (stop, stopped) = watch::channel(false);
    let running = nexus_task::spawn(run(fake.clone(), stopped, waits()));
    until(&fake, State::Refused(END_TO_END_ORG.into())).await;
    stop.send(true).expect("stop");
    running.await.expect("run");
    let states = fake.states.lock().expect("states").clone();
    assert!(!states.contains(&State::Down("revoked".into())), "{states:?}");
    assert_eq!(dials(&fake), 1, "no second dial before the long wait");
}

#[test]
fn a_busy_gateway_is_dialled_after_its_retry_after() {
    let busy = DialError {
        status: Some(503),
        retry_after: Some(Duration::from_secs(7)),
        ..DialError::network("")
    };
    let (state, wait) = refusal(&busy, &waits(), Duration::from_secs(1));
    assert_eq!(state, State::Down("busy".into()));
    assert!(
        wait >= Duration::from_secs(7) && wait <= Duration::from_secs(12),
        "{wait:?}"
    );
}
