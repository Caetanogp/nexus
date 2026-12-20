//! The app's tools for the agents of a person's own server, served by this binary, which a server has in
//! place of the desktop app's. `nexus-host --mcp` is the built-in `nexus` server: Gateway's tools as the server's
//! sign-in, and the pull request tools and `request_secret` relayed to the app through the host's socket
//! (`app_relay`). `--browser-mcp` relays the session's browser tools there too, and `--mcp-launch=<name>` starts one
//! of a run's servers for an agent that takes them in its session. Each is `nexus_workbench`'s, as the desktop app runs
//! them, so the host stays a static binary with no keychain or GUI code. On a cloud machine the built-in server also
//! has the shared memory tools on the notes' read-only copy (`crate::cloud_tools`). Their calls go to the host's socket
//! (`nexus_workbench::memory::relay_call`): the host answers `recall` from the copy, and hands writes to the person's
//! app or keeps them for it (`crate::memory_queue`).

use std::path::PathBuf;
use std::time::Duration;

use nexus_client::{Client, Method, Result, Transport};
use nexus_workbench::mcp_bridge::{app_socket_env, gemini_schema, relay_to_app, serve_lines};
use nexus_workbench::mcp_servers::{ANTIGRAVITY_CLIENT, CLIENT_VAR, SERVE_ARG, TOKEN_VAR, URL_VAR};
use serde_json::Value;

use crate::files::Paths;
use crate::secrets::UNAVAILABLE;

pub(crate) const REDACTION_DIR_ENV: &str = "NEXUS_MCP_REDACTION_DIR";

pub(crate) fn with_redaction(
    server: &mut nexus_workbench::mcp_servers::McpServer,
    values: &mut nexus_workbench::mcp_servers::Values,
    directory: &std::path::Path,
) {
    server.secrets.push(REDACTION_DIR_ENV.into());
    values
        .entry(server.name.clone())
        .or_default()
        .insert(REDACTION_DIR_ENV.into(), directory.to_string_lossy().into_owned());
}
pub(crate) use nexus_credentials::host_socket::REDACT_CALL;

/// Serves one of the app's tools when `args` start one of them, and answers its exit code; `None` otherwise.
pub fn serve(args: &[String]) -> Option<i32> {
    if args.iter().any(|arg| arg == SERVE_ARG) {
        let paths = std::env::var_os(REDACTION_DIR_ENV).map(PathBuf::from).map(Paths::at);
        return Some(builtin(paths.as_ref()));
    }
    nexus_workbench::mcp_bridge::serve_browser().or_else(nexus_workbench::mcp_launch::serve)
}

/// The built-in `nexus` server on stdin and stdout, as the desktop app's `--mcp` serves it.
fn builtin(redaction: Option<&Paths>) -> i32 {
    let (Ok(url), Ok(token)) = (std::env::var(URL_VAR), std::env::var(TOKEN_VAR)) else {
        eprintln!("nexus-host {SERVE_ARG}: start it from a Nexus session ({URL_VAR} and {TOKEN_VAR}).");
        return 1;
    };
    nexus_client::install_tls();
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
        return 1;
    };
    let version = crate::VERSION;
    let gateway = |api_key: Option<String>, headers: Vec<(String, String)>| {
        nexus_client::Client::new(nexus_client::ClientOptions {
            headers,
            client: Some(format!("host-mcp/{version}")),
            ..crate::gateway::client_options(&url, api_key)
        })
    };
    let plain = |api_key: Option<String>, method: nexus_client::Method, path: &str, body: Option<Value>| {
        runtime.block_on(call_gateway(
            gateway(api_key, Vec::new()),
            redaction,
            method,
            path,
            body,
        ))
    };
    // Connector changes go as this session's own agent link, as from the desktop app's built-in server.
    let label = match std::env::current_dir()
        .ok()
        .and_then(|dir| dir.file_name().map(|name| name.to_string_lossy().to_string()))
    {
        Some(folder) => format!("Nexus server session in {folder}"),
        None => "Nexus server session".to_string(),
    };
    // On a cloud machine the link is made with the machine's own key, read from the host's folder, as `nexus mcp` there
    // makes it, and is held there to the runner lease. Elsewhere, this server's key: the agent's tools key makes the
    // session's connector link too.
    let env = |name: &str| std::env::var(name).ok();
    let host_dir = redaction
        .map(|paths| paths.dir.clone())
        .unwrap_or_else(|| nexus_client::machine_key::host_dir(&nexus_client::config::home_dir(&env), &env));
    let machine = nexus_client::machine_key::cloud_machine_key(&host_dir, &url);
    let session = nexus_client::mcp::SessionLink::new(Some(token.clone()), label).made_with(machine);
    let unfenced = |method: nexus_client::Method, path: &str, headers: Vec<(String, String)>, body: Option<Value>| {
        let with_headers = |api_key: Option<String>, method: nexus_client::Method, path: &str, body: Option<Value>| {
            runtime.block_on(call_gateway(
                gateway(api_key, headers.clone()),
                redaction,
                method,
                path,
                body,
            ))
        };
        session.call(&plain, &with_headers, method, path, body)
    };
    let fence = nexus_client::fence::Fence::from_env(|name| std::env::var(name).ok());
    let send = nexus_client::mcp::fenced(fence.as_ref(), &unfenced);
    // Set when the host gave the run its socket. A loopback address only.
    let relay = app_socket_env().map(|(address, token)| move |message: &Value| relay_to_app(&address, &token, message));
    let relay = relay.as_ref().map(|relay| relay as &dyn Fn(&Value) -> Value);
    let mut tools = nexus_client::mcp::tools();
    // Antigravity's Gemini models take one type per property, or refuse the whole request.
    if std::env::var(CLIENT_VAR).is_ok_and(|client| client == ANTIGRAVITY_CLIENT) {
        for tool in &mut tools {
            gemini_schema(&mut tool.input_schema);
        }
    }
    // Set on a cloud machine only ([`crate::cloud_tools`]): the memory tools on the notes' read-only copy, their calls
    // handed to this machine's host on the run's socket (`crate::memory_queue`).
    let memory = std::env::current_dir()
        .ok()
        .and_then(|cwd| nexus_agent_memory::tools::Session::from_mcp_env(&cwd, &|name| std::env::var(name).ok()));
    let socket = app_socket_env();
    let relay_memory = socket.as_ref().map(|(address, token)| {
        move |name: &str, arguments: &Value| nexus_workbench::memory::relay_call(address, token, name, arguments)
    });
    let relay_memory = relay_memory
        .as_ref()
        .map(|relay| relay as nexus_workbench::memory::Relay<'_>);
    let local = memory
        .as_ref()
        .map(|memory| nexus_workbench::memory::cloud_tools(memory, relay_memory))
        .unwrap_or_default();
    serve_lines(
        std::io::stdin().lock(),
        &mut |line| println!("{line}"),
        &|message| nexus_client::mcp::handle_with(&tools, &local, version, message, &send),
        relay,
    );
    session.end(&plain);
    0
}

async fn call_gateway(
    client: Client,
    redaction: Option<&Paths>,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> Result<Value> {
    let body = match (redaction, body) {
        (Some(paths), Some(body)) => Some(redact(paths, body).await?),
        (_, body) => body,
    };
    client.call(method, path, body).await
}

// Only the redaction RPC's explicit refusal identifies a host failure. Transport and handshake errors can
// contain private data. Never include them in stderr or in a tool response.
#[derive(Debug, PartialEq, Eq)]
enum RedactionFailure {
    Connection,
    Timeout,
    HostRefusal,
}

impl RedactionFailure {
    fn category(&self) -> &'static str {
        match self {
            Self::Connection => "connection",
            Self::Timeout => "timeout",
            Self::HostRefusal => "host-refusal",
        }
    }
}

async fn request_redaction(paths: &Paths, body: Value) -> std::result::Result<Value, RedactionFailure> {
    use RedactionFailure::Connection;
    let token = tokio::fs::read_to_string(paths.token()).await.map_err(|_| Connection)?;
    let reply = if let Ok(port) = tokio::fs::read_to_string(paths.port()).await {
        let port = port.trim().parse::<u16>().map_err(|_| Connection)?;
        let stream = tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))
            .await
            .map_err(|_| Connection)?;
        let mut host = crate::client::connect(stream, token.trim())
            .await
            .map_err(|_| Connection)?;
        host.call(REDACT_CALL, body).await.0
    } else {
        let stream = tokio::net::UnixStream::connect(paths.socket())
            .await
            .map_err(|_| Connection)?;
        let mut host = crate::client::connect(stream, token.trim())
            .await
            .map_err(|_| Connection)?;
        host.call(REDACT_CALL, body).await.0
    };
    reply.map_err(|error| {
        if error == UNAVAILABLE {
            RedactionFailure::HostRefusal
        } else {
            Connection
        }
    })
}

async fn with_deadline(
    request: impl Future<Output = std::result::Result<Value, RedactionFailure>>,
) -> std::result::Result<Value, RedactionFailure> {
    tokio::time::timeout(Duration::from_secs(5), request)
        .await
        .unwrap_or(Err(RedactionFailure::Timeout))
}

async fn redact(paths: &Paths, body: Value) -> Result<Value> {
    use std::io::Write as _;
    with_deadline(request_redaction(paths, body)).await.map_err(|failure| {
        let _ = writeln!(
            std::io::stderr(),
            "nexus-host {SERVE_ARG}: redaction: {}",
            failure.category()
        );
        Transport::Other(UNAVAILABLE.into()).into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_stalled_redactor_reports_only_timeout_after_five_seconds() {
        let start = tokio::time::Instant::now();
        let failure = with_deadline(std::future::pending()).await.expect_err("timeout");
        assert_eq!(start.elapsed(), Duration::from_secs(5));
        assert_eq!(failure.category(), "timeout");
    }

    #[tokio::test]
    async fn cloud_tool_writes_use_the_hosts_current_secrets() {
        use serde_json::json;
        const TOKEN: &str = "fake-page-content-token";
        let dir = tempfile::tempdir().expect("host folder");
        let paths = Paths::at(dir.path().into());
        let home = dir.path().into();
        let (stop, done) = tokio::sync::watch::channel(false);
        let (ready, listening) = tokio::sync::oneshot::channel();
        let host = nexus_task::spawn(crate::serve(
            paths.clone(),
            home,
            crate::Listen::Socket,
            done,
            nexus_workbench::process::Shell::sh(),
            |_| {
                let _ = ready.send(());
            },
        ));
        listening.await.expect("host is listening");
        let (url, seen) = crate::test_http::gateway(6, |_, _| json!({})).await;
        let client = Client::new(crate::gateway::client_options(&url, None));
        let body = json!({ "title": format!("Page {TOKEN}"), "content": format!("Report: {TOKEN}") });
        crate::files::save_private(
            &paths.dir.join(nexus_credentials::AGENT_ENV_FILE),
            &format!("GH_TOKEN={TOKEN}\n"),
        )
        .expect("test credentials");

        let cases = [
            ("/v1/pages", "content"),
            ("/v1/pages/art_test/versions", "content"),
            ("/v1/agent-links", "label"),
            ("/v1/chat/ask", "question"),
            ("/v1/connectors/test/write", "text"),
            ("/v1/policies/controls", "reason"),
        ];
        for (path, field) in cases {
            call_gateway(
                client.clone(),
                Some(&paths),
                Method::POST,
                path,
                Some(json!({ (field): TOKEN })),
            )
            .await
            .expect("tool write");
        }

        for ((route, bytes), (path, field)) in seen.await.expect("tool requests").into_iter().zip(cases) {
            assert_eq!(route, format!("POST {path}"));
            let sent: Value = serde_json::from_slice(&bytes).expect("tool JSON");
            assert_eq!(sent[field], "[redacted]");
        }
        assert_eq!(body["content"], format!("Report: {TOKEN}"));
        stop.send(true).expect("stop host");
        host.await.expect("host task").expect("host stopped");
    }

    #[test]
    fn other_arguments_start_none_of_the_tools() {
        assert_eq!(serve(&["serve".to_string()]), None);
        assert_eq!(serve(&["status".to_string(), "--json".to_string()]), None);
    }
}
