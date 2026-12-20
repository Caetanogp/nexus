//! Gateway's consent record speaks the `serve` contract: without its header, Gateway answers as for an end-to-end
//! organization, and `viewersReady` comes with the record.
use super::*;
use crate::session_sync::keystore::KeyStore;
use bytes::Bytes;
use http_body_util::Full;
use hyper::{Request, Response, body::Incoming, server::conn::http1, service::service_fn};
use hyper_util::rt::TokioIo;
use nexus_client::{Client, ClientOptions};
use std::convert::Infallible;

/// A Gateway that knows one device, and answers the consent record as the contract says.
fn answer(device: &Value, request: &Request<Incoming>) -> Response<Full<Bytes>> {
    let (contract, version) = nexus_link::serve::CONTRACT_HEADER;
    let speaks = request.headers().get(contract).and_then(|value| value.to_str().ok()) == Some(version);
    let (status, answer) = match (request.method().as_str(), request.uri().path()) {
        ("GET", "/v1/auth/whoami") => (200, json!({ "kind": "person", "userId": "ada", "tenantId": "acme" })),
        ("GET", "/v1/devices") => (200, json!({ "devices": [device] })),
        ("GET", "/v1/computers/consent") if speaks => (200, json!({ "endToEnd": false, "viewersReady": true })),
        ("GET", "/v1/computers/consent") => (200, json!({ "endToEnd": true })),
        ("PUT", "/v1/computers/consent") if speaks => (200, json!({})),
        ("PUT", "/v1/computers/consent") => (409, json!({ "error": { "code": "end_to_end_org" } })),
        _ => (404, json!({ "code": "not_found" })),
    };
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(answer.to_string())))
        .expect("response")
}

#[tokio::test]
async fn the_consent_calls_send_the_serve_contract_and_read_viewers_ready() {
    let key = DeviceKey::generate();
    let device = json!({
        "id": "dev_laptop", "kind": "device", "state": "trusted",
        "encryptionKey": e2e::b64u(&key.encryption_key()), "signingKey": e2e::b64u(&key.signing_key()),
        "approvedBy": null, "approvalSignature": null, "approvedAt": "2026-12-01T00:00:00Z",
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("listener");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    let server = nexus_task::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let device = device.clone();
            nexus_task::spawn(async move {
                let service = service_fn(move |request| {
                    let answer = answer(&device, &request);
                    async move { Ok::<_, Infallible>(answer) }
                });
                let _ = http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), service)
                    .await;
            });
        }
    });
    let root = std::env::temp_dir().join(format!("nexus-consent-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).expect("folder");
    let keys = Arc::new(KeyStore::open(&root.join("keys.sqlite3")).expect("keys"));
    let client = Client::new(ClientOptions::new(&url)).with_api_key(Some("token".into()));
    let backend = GatewayBackend::connect(client, "scope".into(), key, keys, true)
        .await
        .expect("backend");

    let record = Backend::remote_control_record(&backend).await.expect("record");
    assert!(!record.end_to_end, "Gateway heard the contract");
    assert!(record.viewers_ready);
    Backend::remote_control_consent(&backend, true)
        .await
        .expect("recorded, not refused as an end-to-end organization");
    server.abort();
    let _ = std::fs::remove_dir_all(&root);
}
