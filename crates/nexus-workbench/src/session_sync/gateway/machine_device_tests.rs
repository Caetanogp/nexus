//! `PUT /v1/computers/{computerId}/machine-devices/{deviceId}`: the runner device signs the same-machine text, and the
//! call carries the person's token and both halves, as Gateway checks them.
use super::*;
use crate::session_sync::MachineProof;
use crate::session_sync::keystore::KeyStore;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Request, Response, body::Incoming, server::conn::http1, service::service_fn};
use hyper_util::rt::TokioIo;
use nexus_client::{Client, ClientOptions};
use std::convert::Infallible;

/// Gateway's checks of one PUT: the token, both signatures over the text it builds, and a fresh `issuedAt`.
struct Fake {
    origin: String,
    device: Value,
    runner: [u8; 32],
    cli: [u8; 32],
}

impl Fake {
    async fn answer(&self, request: Request<Incoming>) -> Response<Full<Bytes>> {
        let (method, path) = (request.method().as_str().to_string(), request.uri().path().to_string());
        let token = request
            .headers()
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .map(String::from);
        let body = request.into_body().collect().await.expect("body").to_bytes();
        let (status, answer) = match (method.as_str(), path.as_str()) {
            ("GET", "/v1/auth/whoami") => (200, json!({ "kind": "person", "userId": "ada", "tenantId": "acme" })),
            ("GET", "/v1/devices") => (200, json!({ "devices": [self.device] })),
            ("PUT", "/v1/computers/c_desk/machine-devices/dev_cli") => self.vouch(token.as_deref(), &body),
            _ => (404, json!({ "error": { "code": "not_found" } })),
        };
        let builder = Response::builder().status(status);
        let body = if status == 204 {
            Bytes::new()
        } else {
            Bytes::from(answer.to_string())
        };
        builder.body(Full::new(body)).expect("response")
    }

    fn vouch(&self, token: Option<&str>, body: &[u8]) -> (u16, Value) {
        if token != Some("Bearer token") {
            return (401, json!({ "error": { "code": "unauthorized" } }));
        }
        let Ok(body) = serde_json::from_slice::<Value>(body) else {
            return (400, json!({ "error": { "code": "invalid_machine_device" } }));
        };
        let field = |name: &str| body[name].as_str().unwrap_or_default().to_string();
        let issued_at = field("issuedAt");
        if issued_at.starts_with("2001") {
            return (409, json!({ "error": { "code": "link_proof_stale" } }));
        }
        let text = nexus_link::auth::same_machine_proof(
            &self.origin,
            "acme",
            "ada",
            "c_desk",
            "dev_desk",
            "dev_cli",
            &issued_at,
        );
        let runner = nexus_link::auth::verify(&self.runner, text.as_bytes(), &field("runnerSignature"));
        let cli = nexus_link::auth::verify(&self.cli, text.as_bytes(), &field("deviceSignature"));
        if runner && cli {
            (204, Value::Null)
        } else {
            (403, json!({ "error": { "code": "invalid_signature" } }))
        }
    }
}

#[tokio::test]
async fn the_runner_vouches_with_both_halves_and_gateways_refusal_names_its_code() {
    let key = DeviceKey::generate();
    let cli = DeviceKey::generate();
    let device = json!({
        "id": "dev_desk", "kind": "device", "state": "trusted",
        "encryptionKey": e2e::b64u(&key.encryption_key()), "signingKey": e2e::b64u(&key.signing_key()),
        "approvedBy": null, "approvalSignature": null, "approvedAt": "2026-12-01T00:00:00Z",
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("listener");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    let fake = Arc::new(Fake {
        origin: nexus_link::auth::origin(&url),
        device,
        runner: key.signing_key(),
        cli: cli.signing_key(),
    });
    let server = nexus_task::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let fake = fake.clone();
            nexus_task::spawn(async move {
                let service = service_fn(move |request| {
                    let fake = fake.clone();
                    async move { Ok::<_, Infallible>(fake.answer(request).await) }
                });
                let _ = http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), service)
                    .await;
            });
        }
    });
    let root = std::env::temp_dir().join(format!("nexus-machine-device-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).expect("folder");
    let keys = Arc::new(KeyStore::open(&root.join("keys.sqlite3")).expect("keys"));
    let client = Client::new(ClientOptions::new(&url)).with_api_key(Some("token".into()));
    let backend = GatewayBackend::connect(client, "scope".into(), key, keys, true)
        .await
        .expect("backend");

    let access = Backend::link_access(&backend).expect("access");
    let half = |issued_at: &str| {
        let text = nexus_link::auth::same_machine_proof(
            &nexus_link::auth::origin(&access.gateway),
            &access.tenant_id,
            &access.person_id,
            "c_desk",
            "dev_desk",
            "dev_cli",
            issued_at,
        );
        let runner = Backend::link_sign(&backend, text.as_bytes()).expect("the runner signs the same-machine text");
        (text, runner)
    };
    let issued_at = "2026-12-04T10:00:00.000Z";
    let (text, runner) = half(issued_at);
    let proof = MachineProof {
        issued_at: issued_at.into(),
        runner_signature: nexus_link::auth::b64(&runner),
        device_signature: nexus_link::auth::b64(&cli.sign(&text)),
    };
    Backend::vouch_machine_device(&backend, "c_desk", "dev_cli", &proof)
        .await
        .expect("Gateway checked both halves");

    let forged = MachineProof {
        device_signature: nexus_link::auth::b64(&[7; 64]),
        ..proof.clone()
    };
    assert_eq!(
        Backend::vouch_machine_device(&backend, "c_desk", "dev_cli", &forged).await,
        Err("invalid_signature".into())
    );
    let stale = "2001-01-01T00:00:00.000Z";
    let (text, runner) = half(stale);
    let late = MachineProof {
        issued_at: stale.into(),
        runner_signature: nexus_link::auth::b64(&runner),
        device_signature: nexus_link::auth::b64(&cli.sign(&text)),
    };
    assert_eq!(
        Backend::vouch_machine_device(&backend, "c_desk", "dev_cli", &late).await,
        Err("link_proof_stale".into())
    );
    assert_eq!(
        Backend::vouch_machine_device(&backend, "c_gone", "dev_cli", &proof).await,
        Err("not_found".into())
    );
    server.abort();
    let _ = std::fs::remove_dir_all(&root);
}
