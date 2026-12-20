//! The direct listener over TLS (LINK.md 10.9), for real: a listener on loopback, a phone that dials it with the
//! computer's certificate pinned, the WebSocket upgrade inside TLS, then the whole link handshake. A plain `ws://` dial
//! on the same port still links, and a phone pinning another certificate gets nothing. Every certificate here is made
//! at runtime.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use nexus_link::auth::Binding;
use nexus_link::channel::{self, Accepted, Out, Responder, Signer, Verifier};
use nexus_link::direct::{self, Direct};
use nexus_link::direct_tls::{self, Tls};
use ring::signature::{Ed25519KeyPair, KeyPair as _};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme, SupportedProtocolVersion};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_rustls::TlsConnector;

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

fn binding() -> Binding {
    Binding {
        gateway_origin: "https://gw.example".into(),
        tenant_id: "org".into(),
        person_id: "person".into(),
        computer_id: "computer".into(),
    }
}

struct Phones(Vec<(String, [u8; 32])>);

impl Verifier for Phones {
    fn phone<'a>(&'a self, device: &'a str) -> BoxFuture<'a, Option<[u8; 32]>> {
        Box::pin(async move { self.0.iter().find(|(id, _)| id == device).map(|(_, key)| *key) })
    }
}

/// The computer: one known phone, and every link it accepts handed to the test.
struct Computer {
    responder: Responder,
    phones: Arc<Phones>,
    linked: mpsc::UnboundedSender<Accepted>,
}

impl Direct for Computer {
    fn responder(&self) -> Option<Responder> {
        Some(self.responder.clone())
    }

    fn verifier(&self, _from: SocketAddr) -> Arc<dyn Verifier> {
        self.phones.clone()
    }

    fn linked(&self, accepted: Accepted, _from: SocketAddr) {
        let _ = self.linked.send(accepted);
    }
}

struct Listening {
    addr: SocketAddr,
    linked: mpsc::UnboundedReceiver<Accepted>,
    tls: Tls,
    phone_sign: Signer,
    computer_key: [u8; 32],
    dir: std::path::PathBuf,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.task.abort();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A direct listener on 127.0.0.1 with a certificate made in a fresh folder.
async fn listen(name: &str) -> Listening {
    let dir = std::env::temp_dir().join(format!("nxl-direct-tls-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let tls = Tls::load_or_create(&dir).expect("certificate");
    let (phone_sign, phone_key) = pair(1);
    let (computer_sign, computer_key) = pair(2);
    let (linked_tx, linked) = mpsc::unbounded_channel();
    let computer = Computer {
        responder: Responder {
            binding: binding(),
            device: "dev_computer".into(),
            sign: computer_sign,
        },
        phones: Arc::new(Phones(vec![("dev_phone".into(), phone_key)])),
        linked: linked_tx,
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let task = nexus_task::spawn(direct::serve(listener, Arc::new(computer), Some(tls.clone())));
    Listening {
        addr,
        linked,
        tls,
        phone_sign,
        computer_key,
        dir,
        task,
    }
}

/// What the Android phone does: accepts exactly the leaf certificate whose SHA-256 is the pin, and ignores names,
/// dates and the chain.
#[derive(Debug)]
struct Pinned {
    pin: String,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if direct_tls::pin(end_entity) == self.pin {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

fn connector(pin: &str, versions: &[&'static SupportedProtocolVersion]) -> TlsConnector {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut config = ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(versions)
        .expect("versions")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pinned {
            pin: pin.into(),
            provider,
        }))
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    TlsConnector::from(Arc::new(config))
}

/// The phone's side of the link on an open WebSocket, then one message each way.
async fn link_and_talk<S: channel::Socket>(socket: S, at: &mut Listening) {
    let phone = channel::connect(
        socket,
        &binding(),
        "dev_phone",
        &at.phone_sign,
        ("dev_computer", at.computer_key),
        Vec::new(),
        None,
    )
    .await
    .expect("the phone links");
    let computer = tokio::time::timeout(Duration::from_secs(10), at.linked.recv())
        .await
        .expect("in time")
        .expect("the computer accepted the link");
    assert_eq!(computer.device, "dev_phone");
    assert_eq!(phone.device, "dev_computer");
    let (mut phone, mut computer) = (phone, computer);
    let ping = serde_json::json!({"type": "unwatch", "threadId": "t"});
    phone.link.outbox.send(Out::Doc(ping.clone())).await.expect("send");
    assert_eq!(computer.link.inbox.recv().await, Some(ping));
    let back = serde_json::json!({"type": "unwatch", "threadId": "u"});
    computer.link.outbox.send(Out::Doc(back.clone())).await.expect("send");
    assert_eq!(phone.link.inbox.recv().await, Some(back));
}

#[tokio::test]
async fn a_phone_pinning_the_certificate_links_over_tls_1_3_and_1_2() {
    let mut at = listen("pinned").await;
    for version in [&rustls::version::TLS13, &rustls::version::TLS12] {
        let tcp = TcpStream::connect(at.addr).await.expect("connect");
        let tls = connector(at.tls.pin(), &[version])
            .connect(ServerName::from(at.addr.ip()), tcp)
            .await
            .expect("the TLS handshake");
        let (_, session) = tls.get_ref();
        assert_eq!(session.alpn_protocol(), Some(&b"http/1.1"[..]));
        assert_eq!(session.protocol_version(), Some(version.version));
        let url = format!("wss://{}{}", at.addr, direct::PATH);
        let (socket, _) = tokio_tungstenite::client_async(url, tls)
            .await
            .expect("the WebSocket upgrade inside TLS");
        link_and_talk(socket, &mut at).await;
    }
}

#[tokio::test]
async fn a_plain_dial_on_the_same_port_still_links() {
    let mut at = listen("plain").await;
    let tcp = TcpStream::connect(at.addr).await.expect("connect");
    let url = format!("ws://{}{}", at.addr, direct::PATH);
    let (socket, _) = tokio_tungstenite::client_async(url, tcp)
        .await
        .expect("the plain upgrade");
    link_and_talk(socket, &mut at).await;
}

#[tokio::test]
async fn a_phone_pinning_another_certificate_gets_nothing() {
    let mut at = listen("wrong").await;
    let other = std::env::temp_dir().join(format!("nxl-direct-tls-other-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&other);
    let wrong = Tls::load_or_create(&other).expect("another certificate");
    assert_ne!(wrong.pin(), at.tls.pin());
    let tcp = TcpStream::connect(at.addr).await.expect("connect");
    let refused = connector(wrong.pin(), &[&rustls::version::TLS13])
        .connect(ServerName::from(at.addr.ip()), tcp)
        .await;
    assert!(refused.is_err(), "the TLS handshake fails on the pin");
    assert!(
        tokio::time::timeout(Duration::from_millis(300), at.linked.recv())
            .await
            .is_err(),
        "no link"
    );
    let _ = std::fs::remove_dir_all(&other);
}

#[tokio::test]
async fn a_wrong_path_inside_tls_is_refused() {
    let at = listen("path").await;
    let tcp = TcpStream::connect(at.addr).await.expect("connect");
    let tls = connector(at.tls.pin(), &[&rustls::version::TLS13])
        .connect(ServerName::from(at.addr.ip()), tcp)
        .await
        .expect("the TLS handshake");
    let url = format!("wss://{}/elsewhere", at.addr);
    assert!(tokio_tungstenite::client_async(url, tls).await.is_err());
}
