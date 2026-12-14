//! On a cloud machine, the host can sign the agent's `nexus` in with a config that names the host's folder
//! ([`CLI_REDACTION_FIELD`]). The CLI then sends each write's JSON body to the host first, over the host's socket in
//! that folder, with the call the built-in `nexus` server uses (`host_redact_mcp_body`): the host replaces the secret values
//! it knows (the agent's credentials, the machine's token, …) with `[redacted]`, and the CLI sends what comes back.
//! When the host cannot answer, the write is refused, as the built-in server refuses it. Without the field (a laptop,
//! a person's own sign-in) bodies go as they are.

use std::path::{Path, PathBuf};

use nexus_credentials::machine_key::CLI_REDACTION_FIELD;
use serde_json::Value;

use crate::config::Config;

/// The refusal when the host could not redact a write, as the host's own (`nexus-host`'s `UNAVAILABLE`).
pub const UNAVAILABLE: &str = "Secret redaction is unavailable.";

/// The host's folder, when the config asks for the host's redaction.
pub fn host_dir(config: &Config) -> Option<PathBuf> {
    config
        .extra
        .get(CLI_REDACTION_FIELD)
        .and_then(Value::as_str)
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
}

/// `body` with the host's known secret values redacted; [`UNAVAILABLE`] when the host could not do it.
pub fn redact(dir: &Path, body: Value) -> Result<Value, &'static str> {
    socket::call(dir, body).map_err(|_| UNAVAILABLE)
}

#[cfg(unix)]
mod socket {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, SocketAddr, TcpStream};
    use std::os::unix::net::UnixStream;
    use std::path::Path;
    use std::time::{Duration, Instant};

    use nexus_credentials::host_socket::{REDACT_CALL, TOKEN_FILE};
    use serde_json::{Value, json};
    use tokio_tungstenite::tungstenite::{Message, WebSocket, client};

    /// As long as the built-in server waits for the host.
    const WAIT: Duration = Duration::from_secs(5);

    /// The host's socket, `<dir>/run/host.sock`, or its loopback port when `<dir>/run/host.port` names one (nexus-host's
    /// `Paths`), with the host's token from `<dir>/token`.
    pub(super) fn call(dir: &Path, body: Value) -> Result<Value, String> {
        let token = std::fs::read_to_string(dir.join(TOKEN_FILE)).map_err(|error| error.to_string())?;
        let run = dir.join("run");
        match std::fs::read_to_string(run.join("host.port")) {
            Ok(port) => {
                let port = port.trim().parse::<u16>().map_err(|error| error.to_string())?;
                let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
                let stream = TcpStream::connect_timeout(&address, WAIT).map_err(|error| error.to_string())?;
                stream.set_read_timeout(Some(WAIT)).map_err(|error| error.to_string())?;
                stream
                    .set_write_timeout(Some(WAIT))
                    .map_err(|error| error.to_string())?;
                exchange(stream, token.trim(), body)
            }
            Err(_) => {
                let stream = UnixStream::connect(run.join("host.sock")).map_err(|error| error.to_string())?;
                stream.set_read_timeout(Some(WAIT)).map_err(|error| error.to_string())?;
                stream
                    .set_write_timeout(Some(WAIT))
                    .map_err(|error| error.to_string())?;
                exchange(stream, token.trim(), body)
            }
        }
    }

    /// The host's protocol (`nexus-host`'s `client::connect` and `Connection::call`): a hello with the token, then one
    /// request, whose answer is `{ "id": 1, "ok": … }` or `{ "id": 1, "error": "…" }`. Pushed events are skipped.
    fn exchange<S: Read + Write>(stream: S, token: &str, body: Value) -> Result<Value, String> {
        let deadline = Instant::now() + WAIT;
        let (mut ws, _) = client("ws://localhost/", stream).map_err(|error| error.to_string())?;
        let hello = json!({ "hello": { "token": token, "protocol": nexus_workbench::api::PROTOCOL } });
        ws.send(Message::text(hello.to_string()))
            .map_err(|error| error.to_string())?;
        let answer = next_json(&mut ws)?;
        if let Some(error) = answer.get("error").and_then(Value::as_str) {
            return Err(error.to_string());
        }
        let request = json!({ "id": 1, "call": REDACT_CALL, "args": body });
        ws.send(Message::text(request.to_string()))
            .map_err(|error| error.to_string())?;
        while Instant::now() < deadline {
            let mut reply = next_json(&mut ws)?;
            if reply.get("id").and_then(Value::as_u64) != Some(1) {
                continue;
            }
            let _ = ws.close(None);
            if let Some(redacted) = reply.get_mut("ok") {
                return Ok(redacted.take());
            }
            return Err(reply["error"].as_str().unwrap_or("no answer").to_string());
        }
        Err("the host did not answer in time".into())
    }

    fn next_json<S: Read + Write>(ws: &mut WebSocket<S>) -> Result<Value, String> {
        loop {
            match ws.read().map_err(|error| error.to_string())? {
                Message::Text(text) => return serde_json::from_str(text.as_str()).map_err(|error| error.to_string()),
                Message::Close(_) => return Err("the host closed the connection".into()),
                _ => {}
            }
        }
    }
}

/// The host's socket is a cloud machine's (Linux): elsewhere the field is never written, and a write that names it is
/// refused rather than sent unredacted.
#[cfg(not(unix))]
mod socket {
    use std::path::Path;

    use serde_json::Value;

    pub(super) fn call(_dir: &Path, _body: Value) -> Result<Value, String> {
        Err("no host socket on this platform".into())
    }
}
