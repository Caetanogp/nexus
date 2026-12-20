//! Nexus's own agent on a cloud machine: its tools key names the machine's cloud session, and with no tools key it
//! does not start on the machine's key.

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;

const SESSION: &str = "cs_0123456789abcdef0123456789abcdef01234567";

/// A Gateway that hands the machine `cm_1` its session and answers the tools route with `tools`. It keeps each tools
/// request body.
async fn gateway(tools: (u16, Value)) -> (String, Arc<Mutex<Vec<Value>>>, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = bodies.clone();
    let server = nexus_task::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buffer = Vec::new();
            let mut chunk = [0u8; 4096];
            let (head, body) = loop {
                let Ok(read) = stream.read(&mut chunk).await else {
                    break (String::new(), String::new());
                };
                if read == 0 {
                    break (String::new(), String::new());
                }
                buffer.extend_from_slice(&chunk[..read]);
                let Some(end) = buffer.windows(4).position(|w| w == b"\r\n\r\n") else {
                    continue;
                };
                let head = String::from_utf8_lossy(&buffer[..end]).to_string();
                let length = head
                    .lines()
                    .find_map(|line| {
                        let (key, value) = line.split_once(':')?;
                        key.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse().ok())?
                    })
                    .unwrap_or(0usize);
                if buffer.len() >= end + 4 + length {
                    break (
                        head,
                        String::from_utf8_lossy(&buffer[end + 4..end + 4 + length]).to_string(),
                    );
                }
            };
            let line = head.lines().next().unwrap_or_default().to_string();
            let (status, answer) = if line.starts_with("POST /v1/cloud/machines/cm_1/runner ") {
                (
                    200,
                    json!({
                        "sessionId": SESSION,
                        "runnerId": "nexus-host:cm_1",
                        "fencingToken": 1,
                        "leaseExpiresAt": "2099-01-01T00:00:00Z",
                    }),
                )
            } else if line.starts_with("POST /v1/agents/tools-token ") {
                seen.lock()
                    .expect("tools bodies")
                    .push(serde_json::from_str(&body).unwrap_or(Value::Null));
                tools.clone()
            } else {
                (
                    404,
                    json!({ "error": { "message": "no such endpoint", "code": "not_found" } }),
                )
            };
            let answer = answer.to_string();
            let reply = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                answer.len()
            );
            let _ = stream.write_all(reply.as_bytes()).await;
        }
    });
    (url, bodies, server)
}

/// A cloud machine's host, signed in to `url`, that runs its agents in machine `cm_1`'s own session.
fn cloud_host(url: &str, dir: &Path) -> Arc<HeadlessHost> {
    let credentials = crate::files::Credentials {
        gateway: url.into(),
        token: "nx_machine".into(),
        org: Some("acme".into()),
        label: "test".into(),
    };
    let host = Arc::new(HeadlessHost::new(
        Some(&credentials),
        dir.to_path_buf(),
        Hub::new(),
        Shell::sh(),
        true,
        LocalProvidersOptIn::Disabled,
    ));
    host.set_cloud_tools(crate::cloud_tools::CloudHost {
        program: dir.join("fake-nexus-host"),
        memory_copy: dir.join("memory"),
    });
    let runners = crate::session_runner::SessionRunners::new("nexus-host:cm_1".into()).on_cloud_machine("cm_1".into());
    host.set_session_runners(Arc::new(runners));
    host
}

fn nexus_request(url: &str) -> LaunchRequest {
    LaunchRequest {
        thread_id: "t_nexus".into(),
        agent: SessionAgent::Nexus,
        cwd: std::env::temp_dir(),
        model: None,
        via: Via::Nexus,
        required_payer: None,
        provider: None,
        account_dir: None,
        args: Vec::new(),
        scope: format!("{url}|acme").into(),
        prompt_counts: None,
        memory_sharing: nexus_agent_memory::Sharing::Off,
    }
}

#[tokio::test]
async fn the_nexus_agent_on_a_cloud_machine_asks_for_a_tools_key_that_names_its_session() {
    nexus_client::install_tls();
    // A Gateway that repeats the session, and an older one that does not: both give the key.
    let named = json!({ "token": "nxa_tools", "tools": true, "session": SESSION });
    let older = json!({ "token": "nxa_tools", "tools": true });
    for tools in [named, older] {
        let dir = tempfile::tempdir().expect("host folder");
        let (url, bodies, server) = gateway((200, tools.clone())).await;
        let host = cloud_host(&url, dir.path());
        // The launch may still stop later (no `nexus` runtime here), but never on the tools key.
        let launched = host.launch(nexus_request(&url)).await;
        if let Err(message) = &launched {
            assert!(!message.contains("tools key"), "{tools}: {message}");
        }
        assert_eq!(*bodies.lock().expect("tools bodies"), [json!({ "session": SESSION })]);
        server.abort();
    }
}

#[tokio::test]
async fn the_nexus_agent_on_a_cloud_machine_still_starts_where_the_tools_route_is_off() {
    nexus_client::install_tls();
    let dir = tempfile::tempdir().expect("host folder");
    let off = json!({ "error": { "message": "no such endpoint", "code": "not_found" } });
    let (url, bodies, server) = gateway((404, off)).await;
    let host = cloud_host(&url, dir.path());
    // The launch may still stop later (no `nexus` runtime here), but never on the tools key.
    if let Err(message) = host.launch(nexus_request(&url)).await {
        assert!(!message.contains("tools key"), "{message}");
    }
    assert_eq!(bodies.lock().expect("tools bodies").len(), 1);
    server.abort();
}

#[tokio::test]
async fn the_nexus_agent_on_a_cloud_machine_does_not_start_on_the_machine_key() {
    nexus_client::install_tls();
    let dir = tempfile::tempdir().expect("host folder");
    let refused = json!({ "error": { "message": "no", "code": "agent_session_token" } });
    let (url, bodies, server) = gateway((403, refused)).await;
    let host = cloud_host(&url, dir.path());
    let refused = host.launch(nexus_request(&url)).await.err();
    assert!(
        refused
            .as_deref()
            .is_some_and(|message| message.contains("tools key") && message.contains("Start a local session")),
        "{refused:?}"
    );
    assert_eq!(bodies.lock().expect("tools bodies").len(), 1);
    server.abort();
}
