use super::*;
use ring::signature::{Ed25519KeyPair, KeyPair as _};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::protocol::Role as WsRole;

fn pair(seed: u8) -> (Signer, [u8; 32]) {
    let key = Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).expect("seed");
    let mut public = [0u8; 32];
    public.copy_from_slice(key.public_key().as_ref());
    let signer: Signer = Arc::new(move |message: &[u8]| {
        let mut out = [0u8; 64];
        out.copy_from_slice(key.sign(message).as_ref());
        out
    });
    (signer, public)
}

struct Phones(Vec<(String, [u8; 32])>);

impl Verifier for Phones {
    fn phone<'a>(&'a self, device: &'a str) -> BoxFuture<'a, Option<[u8; 32]>> {
        Box::pin(async move { self.0.iter().find(|(id, _)| id == device).map(|(_, key)| *key) })
    }
}

fn binding() -> Binding {
    Binding {
        gateway_origin: "https://gw.example".into(),
        tenant_id: "org".into(),
        person_id: "person".into(),
        computer_id: "computer".into(),
    }
}

fn shared() -> &'static Binding {
    static BINDING: std::sync::OnceLock<Binding> = std::sync::OnceLock::new();
    BINDING.get_or_init(binding)
}

async fn sockets() -> (
    WebSocketStream<tokio::io::DuplexStream>,
    WebSocketStream<tokio::io::DuplexStream>,
) {
    let (a, b) = tokio::io::duplex(1 << 20);
    (
        WebSocketStream::from_raw_socket(a, WsRole::Client, None).await,
        WebSocketStream::from_raw_socket(b, WsRole::Server, None).await,
    )
}

#[tokio::test]
async fn a_trusted_phone_links_and_messages_go_both_ways() {
    let (phone_sign, phone_key) = pair(1);
    let (computer_sign, computer_key) = pair(2);
    let (phone_socket, computer_socket) = sockets().await;
    let responder = Responder {
        binding: binding(),
        device: "dev_computer".into(),
        sign: computer_sign,
    };
    let phones = Phones(vec![("dev_phone".into(), phone_key)]);
    let computer = async move { accept(computer_socket, &responder, &phones).await };
    let phone = connect(
        phone_socket,
        shared(),
        "dev_phone",
        &phone_sign,
        ("dev_computer", computer_key),
        Vec::new(),
        None,
    );
    let (computer, phone) = tokio::join!(computer, phone);
    let (mut computer, mut phone) = (computer.expect("computer side"), phone.expect("phone side"));
    assert_eq!(computer.device, "dev_phone");
    assert_eq!(phone.device, "dev_computer");
    let doc = |message: Message| serde_json::to_value(message).expect("json");
    let big = "x".repeat(200_000);
    phone
        .link
        .outbox
        .send(Out::Doc(doc(Message::Unwatch { thread_id: big.clone() })))
        .await
        .expect("send");
    assert_eq!(
        computer.link.inbox.recv().await,
        Some(doc(Message::Unwatch { thread_id: big })),
        "a message over one chunk joins back"
    );
    computer
        .link
        .outbox
        .send(Out::Doc(doc(Message::error(Some("r".into()), "nope", Some("No.")))))
        .await
        .expect("send");
    assert_eq!(
        phone.link.inbox.recv().await,
        Some(doc(Message::error(Some("r".into()), "nope", Some("No."))))
    );
    drop(phone.link.outbox);
    assert_eq!(
        computer.link.inbox.recv().await,
        None,
        "the phone closing ends the link"
    );
}

#[tokio::test]
async fn an_unknown_phone_is_refused() {
    let (phone_sign, _) = pair(1);
    let (computer_sign, computer_key) = pair(2);
    let (phone_socket, computer_socket) = sockets().await;
    let responder = Responder {
        binding: binding(),
        device: "dev_computer".into(),
        sign: computer_sign,
    };
    let phones = Phones(vec![]);
    let computer = async move { accept(computer_socket, &responder, &phones).await };
    let phone = connect(
        phone_socket,
        shared(),
        "dev_phone",
        &phone_sign,
        ("dev_computer", computer_key),
        Vec::new(),
        None,
    );
    let (computer, phone) = tokio::join!(computer, phone);
    assert_eq!(computer.err(), Some(Failure::Auth));
    assert!(
        phone.is_err(),
        "the computer never says who it is to a phone it refused"
    );
}

/// A LAN peer that runs the handshake but cannot sign as a trusted phone gets nothing after message 2: no `auth` with
/// the computer's ids, no error, only the close.
#[tokio::test]
async fn an_unauthenticated_peer_receives_nothing() {
    let (stranger_sign, _) = pair(9);
    let (_, phone_key) = pair(1);
    let (computer_sign, _) = pair(2);
    let (mut peer_socket, computer_socket) = sockets().await;
    let responder = Responder {
        binding: binding(),
        device: "dev_computer".into(),
        sign: computer_sign,
    };
    let phones = Phones(vec![("dev_phone".into(), phone_key)]);
    let computer = nexus_task::spawn(async move { accept(computer_socket, &responder, &phones).await.err() });
    // Even with the right prologue, a peer without a trusted phone's key learns nothing.
    let mut handshake = Handshake::new(Role::Initiator, &binding().prologue());
    let first = handshake.write_message(&[]).expect("message 1");
    peer_socket.send(Frame::Binary(first.into())).await.expect("send");
    let second = next_binary(&mut peer_socket).await.expect("message 2");
    handshake.read_message(&second).expect("read 2");
    let mut transport = handshake.split().expect("split");
    let hash = transport.hash();
    let claim = Message::Auth(Auth {
        device: "dev_phone".into(),
        computer: None,
        sig: auth::b64(&stranger_sign(&auth::auth_message(Side::Phone, &hash))),
        ..Auth::default()
    });
    assert!(send_message(&mut peer_socket, &mut transport, &claim).await);
    assert_eq!(computer.await.expect("task"), Some(Failure::Auth));
    loop {
        match peer_socket.next().await {
            Some(Ok(Frame::Binary(_))) => panic!("an unauthenticated peer was sent a message"),
            Some(Ok(Frame::Close(_))) | None | Some(Err(_)) => break,
            Some(Ok(_)) => continue,
        }
    }
}

#[tokio::test]
async fn a_phone_refuses_a_computer_with_another_key_or_another_binding() {
    let (phone_sign, phone_key) = pair(1);
    let (computer_sign, _) = pair(2);
    let (_, other_key) = pair(3);
    let (phone_socket, computer_socket) = sockets().await;
    let responder = Responder {
        binding: binding(),
        device: "dev_computer".into(),
        sign: computer_sign,
    };
    let phones = Phones(vec![("dev_phone".into(), phone_key)]);
    let computer = async move { accept(computer_socket, &responder, &phones).await };
    let phone = connect(
        phone_socket,
        shared(),
        "dev_phone",
        &phone_sign,
        ("dev_computer", other_key),
        Vec::new(),
        None,
    );
    let (_, phone) = tokio::join!(computer, phone);
    assert_eq!(phone.err(), Some(Failure::Auth));

    let (phone_sign, phone_key) = pair(1);
    let (computer_sign, computer_key) = pair(2);
    let (phone_socket, computer_socket) = sockets().await;
    let responder = Responder {
        binding: binding(),
        device: "dev_computer".into(),
        sign: computer_sign,
    };
    let phones = Phones(vec![("dev_phone".into(), phone_key)]);
    let mut other = binding();
    other.tenant_id = "another-org".into();
    let computer = async move { accept(computer_socket, &responder, &phones).await };
    let phone = connect(
        phone_socket,
        &other,
        "dev_phone",
        &phone_sign,
        ("dev_computer", computer_key),
        Vec::new(),
        None,
    );
    let (computer, phone) = tokio::join!(computer, phone);
    assert!(
        computer.is_err() && phone.is_err(),
        "another organization's prologue fails"
    );
}

/// Before `auth` verifies, a peer cannot make the computer hold a large message: it is cut off past
/// [`AUTH_MAX`], and the verifier is never asked. After `auth`, a message may be large (the first test).
#[tokio::test]
async fn a_peer_that_has_not_signed_in_cannot_send_a_large_message() {
    struct Never;
    impl Verifier for Never {
        fn phone<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Option<[u8; 32]>> {
            panic!("no message reached the identity step")
        }
    }
    let (computer_sign, _) = pair(2);
    let (mut phone_socket, computer_socket) = sockets().await;
    let responder = Responder {
        binding: binding(),
        device: "dev_computer".into(),
        sign: computer_sign,
    };
    let computer = nexus_task::spawn(async move { accept(computer_socket, &responder, &Never).await.err() });
    let mut handshake = Handshake::new(Role::Initiator, &binding().prologue());
    let first = handshake.write_message(&[]).expect("message 1");
    phone_socket.send(Frame::Binary(first.into())).await.expect("send");
    let second = next_binary(&mut phone_socket).await.expect("message 2");
    handshake.read_message(&second).expect("read 2");
    let mut transport = handshake.split().expect("split");
    // Chunks that never end, flagged "more follows": twice the limit.
    let chunk = vec![b' '; frame::CHUNK];
    for _ in 0..(2 * AUTH_MAX / frame::CHUNK + 1) {
        let mut plain = vec![1u8];
        plain.extend_from_slice(&chunk);
        let sealed = transport.encrypt(&plain).expect("seal");
        if phone_socket.send(Frame::Binary(sealed.into())).await.is_err() {
            break;
        }
    }
    assert_eq!(computer.await.expect("task"), Some(Failure::Handshake));
}

#[tokio::test(start_paused = true)]
async fn a_silent_peer_times_out_before_auth() {
    let (computer_sign, _) = pair(2);
    let (_phone_socket, computer_socket) = sockets().await;
    let responder = Responder {
        binding: binding(),
        device: "dev_computer".into(),
        sign: computer_sign,
    };
    let phones = Phones(vec![]);
    assert_eq!(
        accept(computer_socket, &responder, &phones).await.err(),
        Some(Failure::Timeout)
    );
}
