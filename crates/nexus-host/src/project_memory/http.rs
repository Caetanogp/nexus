//! Gateway's project memory routes over HTTP, with the machine's own Nexus key. The key is read at each call: a wake
//! writes a fresh one. Gateway binds it to this machine's live session and project on every call.

use std::path::{Path, PathBuf};
use std::time::Duration;

use bytes::Bytes;
use futures::future::BoxFuture;
use nexus_client::project_memory::{self as routes, GENERATION, IDEMPOTENCY_KEY, REPLAYED, if_match};
use nexus_client::{Client, Exchange, Method};
use serde_json::Value;

use super::ports::{Gateway, Reply, Sent};
use super::request::WriteRequest;
use crate::cloud::CloudFile;
use crate::files::Credentials;

/// One call's bound, retries included. Three fit in the host's bound on a whole memory call.
const CALL: Duration = Duration::from_secs(8);

pub(crate) struct HttpGateway {
    cloud: PathBuf,
    credentials: PathBuf,
}

impl HttpGateway {
    /// The machine whose host folder is `dir` (`cloud.json`, `credentials`).
    pub(crate) fn in_dir(dir: &Path) -> Self {
        Self {
            cloud: dir.join("cloud.json"),
            credentials: dir.join(nexus_credentials::machine_key::CREDENTIALS_FILE),
        }
    }

    fn client(&self, method: &Method) -> Result<Client, String> {
        let credentials = Credentials::load(&self.credentials).ok_or("the machine has no Nexus key")?;
        let gateway = CloudFile::load(&self.cloud)
            .and_then(|file| file.gateway_url)
            .filter(|url| !url.trim().is_empty())
            .unwrap_or_else(|| credentials.gateway.clone());
        Ok(Client::new(options(&gateway, credentials.token, method)))
    }

    async fn send(&self, method: Method, path: String, extra: Vec<(String, String)>, body: Option<&Value>) -> Sent {
        let client = self.client(&method)?;
        let body = body.map(|body| Bytes::from(serde_json::to_vec(body).unwrap_or_default()));
        match tokio::time::timeout(CALL, client.exchange(method, &path, &extra, body)).await {
            Err(_) => Err("Gateway did not answer in time".into()),
            Ok(Err(error)) => Err(error.to_string()),
            Ok(Ok(exchange)) => Ok(reply(exchange)),
        }
    }
}

/// The client's options for a call with `method`. A write is sent once per call: a retry inside the client could
/// commit, lose its answer, then meet a refusal the host would take for the whole call's outcome. The agent's retry,
/// with the same key, is the only one.
fn options(gateway: &str, token: String, method: &Method) -> nexus_client::ClientOptions {
    nexus_client::ClientOptions {
        retry: *method == Method::GET,
        ..crate::gateway::client_options(gateway, Some(token))
    }
}

/// An answer as the ports read it: its status, `error.code` and body, and whether it is a replay.
fn reply(exchange: Exchange) -> Reply {
    let body: Value = serde_json::from_slice(&exchange.body).unwrap_or(Value::Null);
    let code = body["error"]["code"].as_str().map(String::from);
    let replayed = exchange
        .headers
        .iter()
        .any(|(name, value)| name.eq_ignore_ascii_case(REPLAYED) && value.trim().eq_ignore_ascii_case("true"));
    Reply {
        status: exchange.status,
        code,
        body,
        replayed,
    }
}

/// The headers a recorded write is sent with, the same at every send.
fn write_headers(request: &WriteRequest) -> Vec<(String, String)> {
    let mut headers = vec![
        (IDEMPOTENCY_KEY.to_string(), request.key.clone()),
        (GENERATION.to_string(), request.generation.to_string()),
    ];
    if let Some(revision) = request.if_match {
        headers.push(("If-Match".into(), if_match(revision as i64)));
    }
    headers
}

impl Gateway for HttpGateway {
    fn state<'a>(&'a self, project: &'a str) -> BoxFuture<'a, Sent> {
        Box::pin(self.send(Method::GET, routes::memory(project), Vec::new(), None))
    }

    fn snapshot<'a>(&'a self, project: &'a str, page: Option<&'a str>) -> BoxFuture<'a, Sent> {
        let path = routes::snapshot(project, Some(routes::PAGE_LIMIT), page);
        Box::pin(self.send(Method::GET, path, Vec::new(), None))
    }

    fn changes<'a>(&'a self, project: &'a str, cursor: &'a str) -> BoxFuture<'a, Sent> {
        let path = routes::changes(project, cursor, Some(routes::PAGE_LIMIT));
        Box::pin(self.send(Method::GET, path, Vec::new(), None))
    }

    fn write<'a>(&'a self, request: &'a WriteRequest) -> BoxFuture<'a, Sent> {
        let method = Method::from_bytes(request.method.as_bytes()).unwrap_or(Method::POST);
        Box::pin(self.send(
            method,
            request.path.clone(),
            write_headers(request),
            request.body.as_ref(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_read_is_retried_inside_the_client() {
        for (method, retried) in [
            (Method::GET, true),
            (Method::POST, false),
            (Method::PUT, false),
            (Method::DELETE, false),
        ] {
            assert_eq!(
                options("https://gw.example", "k".into(), &method).retry,
                retried,
                "{method}"
            );
        }
    }

    #[test]
    fn a_write_names_its_key_generation_and_revision_and_a_replay_is_read_from_its_header() {
        let request = WriteRequest {
            method: "PUT".into(),
            path: routes::note("prj_1", "note_abcdefgh"),
            note: "note_abcdefgh".into(),
            if_match: Some(3),
            key: "op-1".into(),
            generation: 2,
            body: None,
        };
        let headers = write_headers(&request);
        assert!(headers.contains(&(IDEMPOTENCY_KEY.into(), "op-1".into())));
        assert!(headers.contains(&(GENERATION.into(), "2".into())));
        assert!(headers.contains(&("If-Match".into(), "\"3\"".into())));

        let answer = reply(Exchange {
            status: 409,
            headers: vec![("idempotent-replayed".into(), "true".into())],
            body: Bytes::from_static(br#"{"error":{"code":"note_deleted","details":{"revision":4}}}"#),
        });
        assert_eq!((answer.code.as_deref(), answer.replayed), (Some("note_deleted"), true));
    }
}
