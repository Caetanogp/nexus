use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nexus_client::agent_entries::Agent;
use nexus_credentials::{Delivery, Kind};
use percent_encoding::percent_decode_str;
use serde_json::{Map, Value};
use url::Url;

mod redact;

use redact::SecretSet;
pub(crate) use redact::{Redactor, UNAVAILABLE, Unavailable};

pub(crate) const MIN_SECRET_CHARS: usize = 8;

#[derive(Clone)]
pub(crate) struct UploadSecrets {
    pub(crate) files: Arc<crate::agent_files::AgentFiles>,
    pub(crate) values: HistorySecrets,
}

impl UploadSecrets {
    pub(crate) async fn snapshot(&self) -> Result<Redactor, Unavailable> {
        let files = self.files.clone();
        let values = self.values.clone();
        tokio::task::spawn_blocking(move || {
            files.learn_history_secrets();
            values.snapshot()
        })
        .await
        .map_err(|_| Unavailable)
    }

    #[cfg(test)]
    pub(crate) fn for_test(directory: &std::path::Path) -> Self {
        let values = HistorySecrets::default();
        let files =
            crate::agent_files::AgentFiles::new(directory.to_path_buf()).with_history_secrets(Some(values.clone()));
        Self {
            files: Arc::new(files),
            values,
        }
    }
}

const MAX_SOCKET_SECRET_BYTES: usize = 256 * 1024;
const ANTHROPIC_CUSTOM_HEADERS: &str = "ANTHROPIC_CUSTOM_HEADERS";

/// Values already seen by the host. Keep rotations in memory for events waiting to upload.
#[derive(Clone, Default)]
pub(crate) struct HistorySecrets(Arc<Mutex<SecretSet>>);

impl HistorySecrets {
    #[cfg(test)]
    pub(crate) fn hides(&self, text: &str) -> bool {
        self.snapshot().body(text).as_deref() == Some("[redacted]")
    }

    pub(crate) fn remember<'a>(&self, values: impl IntoIterator<Item = &'a str>) {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remember(values);
    }

    /// For the credentials socket, which Windows has none of (`git_push`).
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) fn remember_socket_token(&self, token: &str) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remember_socket_token(token, MAX_SOCKET_SECRET_BYTES)
    }

    pub(crate) fn snapshot(&self) -> Redactor {
        self.0.lock().unwrap_or_else(|error| error.into_inner()).snapshot()
    }

    pub(crate) fn remember_process_env(&self) {
        let env: HashMap<_, _> = credential_variables()
            .filter_map(|name| Some((name, std::env::var(name).ok()?)))
            .collect();
        self.remember_credential_env(|name| env.get(name).map(String::as_str));
    }

    pub(crate) fn remember_agent_env(&self, env: &HashMap<String, String>) {
        self.remember_credential_env(|name| env.get(name).map(String::as_str));
    }

    fn remember_credential_env<'a>(&self, get: impl Fn(&str) -> Option<&'a str>) {
        let custom_headers = get(ANTHROPIC_CUSTOM_HEADERS)
            .into_iter()
            .flat_map(str::lines)
            .filter_map(|line| line.split_once(':'))
            .flat_map(|(name, value)| credential_header_values(name.trim(), value));
        self.remember(credential_variables().filter_map(&get).chain(custom_headers));
    }

    pub(crate) async fn remember_gh_token(&self, command: std::process::Command) {
        let mut command = tokio::process::Command::from(command);
        command
            .env_remove(crate::git_push::TOKEN_KEY)
            .env_remove(crate::git_push::OTHER_TOKEN_KEY);
        command
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        if let Ok(Ok(output)) = tokio::time::timeout(Duration::from_secs(5), command.output()).await
            && output.status.success()
            && let Ok(token) = std::str::from_utf8(&output.stdout)
            && crate::git_push::usable(token.trim())
        {
            self.remember([token.trim()]);
        }
    }

    pub(crate) fn remember_mcp_credentials(&self, servers: &Map<String, Value>) {
        let mut secrets = Vec::new();
        for server in servers.values() {
            if let Some(env) = server.get("env").and_then(Value::as_object) {
                for (key, value) in env.iter().filter_map(|(key, value)| Some((key, value.as_str()?))) {
                    if credential_name(key) {
                        secrets.push(Cow::Borrowed(value));
                    }
                    if let Ok(url) = Url::parse(value)
                        && let Some(password) = url.password()
                    {
                        remember_url_part(&mut secrets, password);
                    }
                }
            }
            if let Some(headers) = server.get("headers").and_then(Value::as_object) {
                for (name, value) in headers.iter().filter_map(|(name, value)| Some((name, value.as_str()?))) {
                    secrets.extend(credential_header_values(name, value).map(Cow::Borrowed));
                }
            }
            if let Some(url) = server
                .get("url")
                .and_then(Value::as_str)
                .and_then(|url| Url::parse(url).ok())
            {
                if let Some(password) = url.password() {
                    remember_url_part(&mut secrets, password);
                }
                let username = url.username();
                if url.password().is_none()
                    || percent_decode_str(username)
                        .decode_utf8_lossy()
                        .chars()
                        .take(20)
                        .count()
                        == 20
                {
                    remember_url_part(&mut secrets, username);
                }
                let raw_query = url.query().into_iter().flat_map(|query| query.split('&'));
                for (key, value) in raw_query.filter_map(|pair| pair.split_once('=')) {
                    if credential_name(&percent_decode_str(key).decode_utf8_lossy()) {
                        remember_url_part(&mut secrets, value);
                    }
                }
                secrets.extend(
                    url.query_pairs()
                        .filter(|(key, _)| credential_name(key))
                        .map(|(_, value)| Cow::Owned(value.into_owned())),
                );
            }
        }
        self.remember(secrets.iter().map(|value| value.as_ref()));
    }
}

#[cfg(test)]
#[path = "secrets_tests.rs"]
mod tests;

fn credential_variables() -> impl Iterator<Item = &'static str> {
    let provider_keys = Agent::ALL
        .into_iter()
        .flat_map(|agent| agent.entry().billing.plan_overrides.iter().copied());
    Kind::ALL
        .into_iter()
        .flat_map(Kind::env_names)
        .chain(provider_keys.filter(|name| name.ends_with("_API_KEY") || *name == ANTHROPIC_CUSTOM_HEADERS))
}

fn remember_url_part(values: &mut Vec<Cow<'_, str>>, part: &str) {
    if !part.is_empty() {
        values.push(Cow::Owned(part.to_owned()));
        values.push(Cow::Owned(percent_decode_str(part).decode_utf8_lossy().into_owned()));
    }
}

fn credential_name(name: &str) -> bool {
    if credential_variables().any(|registered| registered.eq_ignore_ascii_case(name)) {
        return true;
    }
    let name = name.to_ascii_uppercase();
    let segments: Vec<_> = name.split(['_', '-']).filter(|segment| !segment.is_empty()).collect();
    segments.iter().any(|segment| {
        matches!(
            *segment,
            "KEY"
                | "TOKEN"
                | "SECRET"
                | "PASSWORD"
                | "PASS"
                | "PWD"
                | "PAT"
                | "DSN"
                | "CREDENTIAL"
                | "CREDENTIALS"
                | "COOKIE"
        )
    }) || segments.last() == Some(&"AUTH")
        || (segments.contains(&"SESSION") && segments.contains(&"ID"))
        || segments.windows(2).any(|pair| pair == ["CONNECTION", "STRING"])
}

fn credential_header_values<'a>(name: &str, value: &'a str) -> impl Iterator<Item = &'a str> + use<'a> {
    let name = name.to_ascii_lowercase();
    let sensitive = credential_headers().any(|header| header.eq_ignore_ascii_case(&name))
        || ["auth", "token", "key", "secret", "cookie", "session"]
            .into_iter()
            .any(|part| name.contains(part));
    let trimmed = value.trim();
    let token = trimmed.split_once(char::is_whitespace).and_then(|(scheme, token)| {
        (scheme.eq_ignore_ascii_case("Bearer") || scheme.eq_ignore_ascii_case("Basic")).then_some(token.trim())
    });
    [Some(value), Some(trimmed), token]
        .into_iter()
        .flatten()
        .filter(move |_| sensitive)
}

fn credential_headers() -> impl Iterator<Item = &'static str> {
    Kind::ALL
        .into_iter()
        .flat_map(|kind| kind.definition().deliveries())
        .filter_map(|(_, delivery)| match delivery {
            Delivery::Header(name) => Some(*name),
            _ => None,
        })
}
