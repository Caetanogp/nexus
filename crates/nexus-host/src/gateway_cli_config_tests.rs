//! The agents' own empty CLI config (`nexus_workbench::agent_cli_config`): on a person's own server with the switch on,
//! an agent's `NEXUS_CONFIG` names the empty config in the host's folder. A cloud machine keeps the config of the
//! session's own key that it already writes.

use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;

/// A Gateway that answers what a launch asks: the session, and nothing for the rest.
async fn gateway() -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    let server = nexus_task::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            nexus_task::spawn(async move {
                let mut buffer = Vec::new();
                let mut chunk = [0u8; 4096];
                let head = loop {
                    let Ok(read) = stream.read(&mut chunk).await else {
                        return;
                    };
                    if read == 0 {
                        return;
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
                        break head;
                    }
                };
                let path = head.split_whitespace().nth(1).unwrap_or("/");
                let (status, body) = match path {
                    "/v1/agents/sessions" => (200, json!({ "id": "ses_1" })),
                    "/v1/models?status=all" => (200, json!({ "data": [] })),
                    _ => (404, json!({})),
                };
                let body = body.to_string();
                let reply = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            });
        }
    });
    (url, server)
}

fn host(url: &str, dir: &Path, on: bool) -> HeadlessHost {
    let credentials = crate::files::Credentials {
        gateway: url.into(),
        token: "nx_test".into(),
        org: Some("acme".into()),
        label: "test".into(),
    };
    HeadlessHost::new(
        Some(&credentials),
        dir.to_path_buf(),
        Hub::new(),
        Shell::sh(),
        true,
        LocalProvidersOptIn::Disabled,
    )
    .with_empty_cli_config(on)
}

fn request(url: &str, agent: SessionAgent, cwd: &Path) -> LaunchRequest {
    LaunchRequest {
        thread_id: "t".into(),
        agent,
        cwd: cwd.to_path_buf(),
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
async fn on_a_server_with_the_switch_on_an_agent_starts_on_an_empty_cli_config() {
    nexus_client::install_tls();
    let dir = tempfile::tempdir().expect("host folder");
    let claude = dir.path().join("claude");
    process::write_fake_script(&claude, "#!/bin/sh\nexit 0\n");
    let (url, server) = gateway().await;
    let empty = dir.path().join(agent_cli_config::DIR);

    let off = host(&url, dir.path(), false);
    off.program_override.set(claude.clone()).expect("program fixture");
    let launched = off
        .launch(request(&url, SessionAgent::Claude, dir.path()))
        .await
        .expect("launch with the switch off");
    assert_ne!(
        launched.spawn.env.get("NEXUS_CONFIG").map(PathBuf::from),
        Some(empty.join(agent_cli_config::FILE)),
        "off by default"
    );
    assert!(!empty.exists());

    let on = host(&url, dir.path(), true);
    on.program_override.set(claude).expect("program fixture");
    let launched = on
        .launch(request(&url, SessionAgent::Claude, dir.path()))
        .await
        .expect("launch with the switch on");
    assert_eq!(
        launched.spawn.env.get("NEXUS_CONFIG").map(PathBuf::from),
        Some(empty.join(agent_cli_config::FILE))
    );
    assert!(empty.is_dir(), "the folder is made");
    assert!(
        !empty.join(agent_cli_config::FILE).exists(),
        "no config is written: the CLI reads it as signed out"
    );
    server.abort();
}

/// A cloud machine's agent keeps the config the host writes for it, which holds the session's own key only
/// (`AgentFiles::nexus_cli`, tested in `agent_files`): the switch adds nothing there.
#[tokio::test]
async fn on_a_cloud_machine_the_switch_leaves_the_sessions_own_config() {
    nexus_client::install_tls();
    let dir = tempfile::tempdir().expect("host folder");
    let codex = dir.path().join("codex");
    process::write_fake_script(
        &codex,
        "#!/bin/sh\nif [ \"$1 $2\" = \"debug models\" ]; then printf '%s' '{\"models\":[]}'; fi\n",
    );
    let (url, server) = gateway().await;
    let host = Arc::new(host(&url, dir.path(), true));
    host.set_cloud_tools(crate::cloud_tools::CloudHost {
        program: dir.path().join("fake-nexus-host"),
        memory_copy: dir.path().join("memory"),
    });
    host.program_override.set(codex).expect("program fixture");
    let launched = host
        .launch(request(&url, SessionAgent::Codex, dir.path()))
        .await
        .expect("cloud launch");
    assert_ne!(
        launched.spawn.env.get("NEXUS_CONFIG").map(PathBuf::from),
        Some(dir.path().join(agent_cli_config::DIR).join(agent_cli_config::FILE))
    );
    assert!(!dir.path().join(agent_cli_config::DIR).exists());
    server.abort();
}
