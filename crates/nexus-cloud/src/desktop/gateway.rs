//! Cloud machines through Gateway: Nexus
//! holds the provider account, so the app never sees a provider key. A session's start goes to Gateway's
//! `/v1/sessions`; a machine's calls go to `/v1/cloud/machines` with the person's Nexus sign-in (`nexus_client::Client`:
//! the token from the keychain, the organization it belongs to, an `Idempotency-Key` on every write), and Gateway calls
//! boat.
//!
//! [`GatewayCloud`] is `nexus_cloud::Provider` for the cloud link (wake, wait, register this device's SSH key, pin the
//! host key), plus what only Gateway has: the person's machines ([`GatewayCloud::list`]). Gateway makes a machine only
//! for a session (`nexus_cloud::desktop::sessions::start`), never on its own. Gateway decides when a machine sleeps,
//! from its host's heartbeat.

use std::time::Duration;

use crate::{Error, ExecOutput, Machine, Provider, Result, Size, Spec, SshAccess, State};
use futures::future::BoxFuture;
use nexus_client::connectors::{self, Connection, Connections, GithubRepositories};
use nexus_client::{Client, CoreError, Error as ClientError, Transport};
use nexus_remote::relay::RelayLink;
use nexus_workbench::clone::{Source, github_key};
use serde_json::{Value, json};

use super::history::{HistoryPage, Page};
use super::{CloudRepo, MACHINE_ONLY_FOR_A_SESSION, bot_plan};

/// Gateway's machine (`{id, name, sessionId, title, provider, size, state, error, createdAt, sleepingSince, queuedUntil,
/// stopReason, hostOnline}`).
#[derive(Debug, Clone, PartialEq)]
pub struct GatewayMachine {
    pub id: String,
    pub name: String,
    /// The session it is for (Gateway's `cs_…`); None on a machine made before sessions had their own.
    pub session_id: Option<String>,
    /// The session's title, for the other devices' sidebars.
    pub title: Option<String>,
    pub provider: String,
    pub size: String,
    /// Its virtual CPUs and memory in GB (`vcpu`, `memoryGB`); None when Gateway does not say.
    pub vcpu: Option<u32>,
    pub memory_gb: Option<u32>,
    /// The screens' `CloudState` (`queued`, `creating`, `ready`, `sleeping`…).
    pub state: String,
    pub error: Option<String>,
    /// Unix ms.
    pub created_at: Option<i64>,
    pub sleeping_since: Option<i64>,
    /// While queued: when Nexus expects room for it (unix ms).
    pub queued_until: Option<i64>,
    /// Why it stopped (`idle`, `resize`, …), while it is stopped.
    pub stop_reason: Option<String>,
    /// Whether its host's line to Gateway is up (the relay), so the app reaches it through Gateway.
    /// None from a Gateway that does not say (before the relay): the app reaches it over SSH at once.
    pub host_online: Option<bool>,
}

/// Whether cloud machines can be used at all, as Gateway answered: the screens' `CloudAvailability`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    /// 503 `cloud_unavailable`: this Gateway has no provider account. 503 `cloud_misconfigured`: the provider refuses
    /// its key. Either way only an operator fixes it, and no wait retries it.
    Unconfigured,
    /// 403 `cloud_not_enabled`: cloud machines are off for this organization.
    NotEnabled,
    /// 403: the person's role may not use cloud machines in this organization.
    NotAllowed,
    /// No Nexus sign-in on this computer.
    SignedOut,
    /// 503 with any other code: Gateway or the provider is struggling. The waits retry; this says so in Settings.
    Degraded,
}

impl Unavailable {
    pub fn reason(&self) -> &'static str {
        match self {
            Unavailable::Unconfigured => "unconfigured",
            Unavailable::NotEnabled => "not_enabled",
            Unavailable::NotAllowed => "not_allowed",
            Unavailable::SignedOut => "signed_out",
            Unavailable::Degraded => "degraded",
        }
    }

    /// What a refused call means for availability, if anything.
    pub fn of(error: &Error) -> Option<Unavailable> {
        match error {
            Error::Api { code, .. } if crate::UNUSABLE.contains(&code.as_str()) => Some(Unavailable::Unconfigured),
            Error::Api { code, .. } if code == "cloud_not_enabled" => Some(Unavailable::NotEnabled),
            Error::Api { status: 403, .. } => Some(Unavailable::NotAllowed),
            Error::Api { status: 503, .. } => Some(Unavailable::Degraded),
            Error::Unauthorized(_) | Error::Api { status: 401, .. } => Some(Unavailable::SignedOut),
            _ => None,
        }
    }
}

/// Gateway's machine list: the machines, and why no new one can start, if so.
#[derive(Debug, Clone, PartialEq)]
pub struct MachineList {
    pub machines: Vec<GatewayMachine>,
    pub unavailable: Option<Unavailable>,
}

/// The list's `unavailable`: the code a start is refused with. A Gateway that does not say, or a null, is no reason.
fn list_unavailable(answer: &Value) -> Option<Unavailable> {
    Some(match answer.get("unavailable")?.as_str()? {
        "cloud_not_enabled" => Unavailable::NotEnabled,
        "cloud_unavailable" | "cloud_misconfigured" => Unavailable::Unconfigured,
        _ => Unavailable::Degraded,
    })
}

/// The time Gateway sends as unix ms or RFC 3339, as unix ms.
fn time(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(n) => n.as_i64(),
        Value::String(text) => super::parse_time(text),
        _ => None,
    }
}

/// A positive whole number, such as a machine's `vcpu`; None when it is absent or not one.
fn count(value: &Value, key: &str) -> Option<u32> {
    value
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| *n > 0)
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

impl GatewayMachine {
    pub fn from_json(value: &Value) -> Option<GatewayMachine> {
        let id = text(value, "id").filter(|id| valid_machine_id(id))?;
        Some(GatewayMachine {
            name: text(value, "name").unwrap_or_else(|| "Cloud".into()),
            provider: text(value, "provider").unwrap_or_else(|| "boat".into()),
            // boat names the size `type`: a Gateway that passes boat's machine through says it there.
            size: text(value, "size")
                .or_else(|| text(value, "type"))
                .unwrap_or_else(|| Size::default().as_str().into()),
            vcpu: count(value, "vcpu"),
            memory_gb: count(value, "memoryGB"),
            state: text(value, "state").unwrap_or_else(|| "starting".into()),
            error: text(value, "error"),
            session_id: text(value, "sessionId").filter(|s| !s.is_empty()),
            title: text(value, "title").filter(|t| !t.trim().is_empty()),
            created_at: time(value.get("createdAt")),
            sleeping_since: time(value.get("sleepingSince")),
            queued_until: time(value.get("queuedUntil")),
            stop_reason: text(value, "stopReason").filter(|r| !r.is_empty()),
            // Present: a bool, and anything else counts as false.
            host_online: value.get("hostOnline").map(|online| online.as_bool().unwrap_or(false)),
            id,
        })
    }

    /// As nexus-cloud's [`Machine`], for the link's waits. A state this app does not know yet counts as starting, so a
    /// wait goes on rather than failing. A queued machine counts as being created (`provider_state` keeps `queued`).
    pub fn machine(&self) -> Machine {
        let state = match self.state.as_str() {
            "creating" | "queued" => State::Creating,
            "ready" => State::Ready,
            "sleeping" => State::Sleeping,
            "stopping" => State::Stopping,
            "failed" => State::Failed {
                message: self
                    .error
                    .clone()
                    .unwrap_or_else(|| "the provider gave no reason".into()),
            },
            "gone" => State::Gone,
            _ => State::Starting,
        };
        Machine {
            id: self.id.clone(),
            name: self.name.clone(),
            state,
            provider_state: self.state.clone(),
            size: Size::parse(&self.size),
            labels: Default::default(),
            stopped_at: self.sleeping_since.map(|ms| ms.to_string()),
            data_expired_at: None,
        }
    }
}

const SIGN_IN: &str = "Sign in to Nexus again to use your cloud machine.";

/// Gateway's machine ids go in a path: letters, digits, `_` and `-` only. A session's own id is
/// [`nexus_client::sessions::valid_id`].
pub fn valid_machine_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

pub(super) fn checked(id: &str) -> Result<&str> {
    if valid_machine_id(id) {
        Ok(id)
    } else {
        Err(Error::Other(format!("{id:?} is not a cloud machine id.")))
    }
}

/// A failed Gateway call as nexus-cloud's [`Error`]: the provider's codes Gateway passes on (`machine_not_running`)
/// stay, so the link still waits for a machine that is starting.
pub fn error(error: ClientError) -> Error {
    match error {
        ClientError::Core(core) => {
            let CoreError {
                status, message, code, ..
            } = *core;
            let code = code.unwrap_or_default();
            match (status, code.as_str()) {
                (401, _) => Error::Unauthorized(SIGN_IN.into()),
                (404, _) => Error::NotFound,
                (409, "snapshot_data_expired") => Error::DataExpired,
                (503, "cloud_unavailable") => Error::Api {
                    status,
                    code,
                    message: "Cloud machines aren't available on this Nexus yet.".into(),
                },
                (503, "cloud_misconfigured") => Error::Api {
                    status,
                    code,
                    message:
                        "Cloud machines can't start: the cloud provider refused Nexus's account. Nexus must fix this."
                            .into(),
                },
                (503, _) => Error::Api {
                    status,
                    code,
                    message: "Cloud machines are having trouble right now. Nexus keeps trying.".into(),
                },
                (402, "budget_exceeded") => Error::OverBudget,
                (403, "cloud_not_enabled") => Error::Api {
                    status,
                    code,
                    message: "Cloud machines are not turned on for this organization.".into(),
                },
                (403, _) => Error::Api {
                    status,
                    code,
                    message: "Your role in this organization can't use cloud machines.".into(),
                },
                _ => Error::Api { status, code, message },
            }
        }
        ClientError::Transport(Transport::Timeout) => Error::Network("Nexus did not answer in time.".into()),
        ClientError::Transport(other) => Error::Network(ClientError::Transport(other).to_string()),
    }
}

/// The machines of Gateway's list: a bare array, or the array under `machines` or `data`. Any other answer is an
/// error, not an empty list: a sync forgets each machine its list leaves out, with this device's key for it.
fn machines_of(answer: &Value) -> Result<Vec<GatewayMachine>> {
    let items = match answer {
        Value::Array(items) => Some(items),
        other => ["machines", "data"]
            .iter()
            .find_map(|key| other.get(key).and_then(Value::as_array)),
    };
    let items = items.ok_or_else(|| {
        Error::Other("Nexus answered the cloud machine list in a form this app does not read.".into())
    })?;
    Ok(items.iter().filter_map(GatewayMachine::from_json).collect())
}

/// One page of the person's own GitHub repositories, as Gateway's `GET /v1/connections/github/repositories`
/// answers it: no token of the person's in this app.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OwnRepos {
    pub repos: Vec<CloudRepo>,
    /// The next page's cursor; None at the last page.
    pub next: Option<String>,
    /// Invalid rows mean that absence from the list does not prove lack of access.
    pub filtered: bool,
}

impl OwnRepos {
    fn from_json(answer: &Value) -> Result<OwnRepos> {
        let Some(rows) = answer.get("repositories").and_then(Value::as_array) else {
            return Err(Error::Other("Gateway did not return a repository list.".into()));
        };
        let page: GithubRepositories = connectors::read(answer);
        if answer.get("nextCursor").is_some_and(|value| !value.is_null()) && page.next_cursor.is_none() {
            return Err(Error::Other("Gateway returned an invalid repository cursor.".into()));
        }
        let repos: Vec<_> = page.repositories.iter().filter_map(own_repo).collect();
        Ok(OwnRepos {
            filtered: repos.len() != rows.len(),
            repos,
            next: page.next_cursor.filter(|cursor| !cursor.is_empty()),
        })
    }
}

/// One repository of Gateway's list.
fn own_repo(repo: &nexus_client::connectors::GithubRepository) -> Option<CloudRepo> {
    let name = repo
        .full_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())?;
    let url = repo.url.as_deref()?.trim();
    if !url.starts_with("https://github.com/") || !github_key(&Source::Url(url.to_string()))?.eq_ignore_ascii_case(name)
    {
        return None;
    }
    Some(CloudRepo {
        name: name.to_string(),
        url: url.to_string(),
        private: repo.private.unwrap_or(false),
        pushed_at: repo.pushed_at.as_deref().and_then(super::parse_time),
    })
}

/// Whether Gateway cannot list the person's repositories through their `github` connection: the sign-in has no own
/// live one (409 `github_connection_required`), or this Gateway is older than the route (404). The app lists them
/// its own way then, as it did before the connection.
pub fn no_github_connection(error: &Error) -> bool {
    match error {
        Error::NotFound | Error::Api { status: 404, .. } => true,
        Error::Api { status: 409, code, .. } => code == "github_connection_required",
        _ => false,
    }
}

/// Whether `connection` is the person's own live `github` connection: its own account (`scope: "user"`) that is
/// `active` and not suspended. The organization's account is another one, and a row that needs reconnecting is not
/// live.
fn is_own_github(connection: &Connection) -> bool {
    connection.connector.as_deref() == Some("github")
        && connection.scope.as_deref() == Some("user")
        && connection.status.as_deref() == Some("active")
        && connection.suspended != Some(true)
}

/// The person's own live `github` connection among Gateway's rows.
pub fn own_github(connections: &Connections) -> Option<Connection> {
    connections
        .connections
        .iter()
        .find(|connection| is_own_github(connection))
        .cloned()
}

/// The stable account ids of the person's own live `github` connections, for when another row joined or left.
pub fn own_github_account_ids(connections: &Connections) -> std::collections::BTreeSet<String> {
    connections
        .connections
        .iter()
        .filter(|connection| is_own_github(connection))
        .filter_map(|connection| connection.account.as_deref())
        .filter(|id| !id.trim().is_empty())
        .map(str::to_owned)
        .collect()
}

/// Keep the API code and message for starts and connector requests. Machine errors use different wording.
pub(super) fn start_error(error: ClientError) -> Error {
    match error {
        ClientError::Core(core) => Error::Api {
            status: core.status,
            code: core.code.unwrap_or_default(),
            message: core.message,
        },
        other => self::error(other),
    }
}

/// The cloud machines API of the Gateway the app is signed in to.
#[derive(Clone)]
pub struct GatewayCloud {
    pub(super) client: Client,
}

impl GatewayCloud {
    /// Over the app's sign-in; None when signed out.
    pub fn new(client: Client) -> Option<GatewayCloud> {
        client.signed_in().then_some(GatewayCloud { client })
    }

    pub(super) fn client(&self) -> &Client {
        &self.client
    }

    /// The person's machines in the current organization.
    pub async fn list(&self) -> Result<MachineList> {
        let answer = self.client.get("/v1/cloud/machines").await.map_err(error)?;
        Ok(MachineList {
            machines: machines_of(&answer)?,
            unavailable: list_unavailable(&answer),
        })
    }

    /// The person's connected accounts and the organization's (`GET /v1/connections`): which connectors they
    /// connected, for the account's GitHub step.
    pub async fn connections(&self) -> Result<Connections> {
        let answer = self.client.get(connectors::CONNECTIONS).await.map_err(start_error)?;
        Ok(connectors::read(&answer))
    }

    /// One page of the person's own GitHub repositories, through the `github` connection they connected in Nexus
    /// (`GET /v1/connections/github/repositories`). Gateway reads the connection's token, so this app holds none.
    pub async fn own_repos(&self, cursor: Option<&str>) -> Result<OwnRepos> {
        let answer = self
            .client
            .get(&connectors::github_repositories(cursor))
            .await
            .map_err(start_error)?;
        OwnRepos::from_json(&answer)
    }

    /// The next of the person's bot runs that waits for their plan, started now; None when none can start.
    pub(super) async fn claim_bot_run(&self, body: &Value) -> Result<Option<bot_plan::Claimed>> {
        let answer = self.client.post(bot_plan::CLAIM, body.clone()).await.map_err(error)?;
        // The client reads an empty answer (204) as an empty object.
        if answer.get("run").is_none() {
            return Ok(None);
        }
        serde_json::from_value(answer)
            .map(Some)
            .map_err(|_| Error::Other("Nexus's answer about the bot run did not read.".into()))
    }

    pub async fn machine(&self, id: &str) -> Result<GatewayMachine> {
        let id = checked(id)?;
        let answer = self
            .client
            .get(&format!("/v1/cloud/machines/{id}"))
            .await
            .map_err(error)?;
        GatewayMachine::from_json(&answer).ok_or_else(|| Error::Other("Nexus answered no machine.".into()))
    }

    /// One page of thread `thread`'s history on machine `id`: the events the machine sent Gateway, readable
    /// while it sleeps. Reading it never wakes the machine. A 404 (a Gateway without history yet, or a machine that is
    /// not the person's) reads as nothing stored, so the app reads the machine as before.
    pub async fn history(&self, id: &str, thread: &str, page: Page, limit: usize) -> Result<HistoryPage> {
        let (id, thread) = (checked(id)?, checked(thread)?);
        let query = page.query(limit);
        match nexus_client::sessions::history_page(&self.client, id, thread, &query)
            .await
            .map_err(error)
        {
            Ok(answer) => Ok(HistoryPage::from_json(&answer)),
            Err(Error::NotFound) => Ok(HistoryPage {
                enabled: true,
                ..HistoryPage::default()
            }),
            Err(error) => Err(error),
        }
    }

    /// The app's way to machine `id`'s host through Gateway (`GET …/connect`, the relay), with the
    /// same sign-in and client headers as every call here.
    pub fn connect(&self, id: &str) -> Result<RelayLink> {
        let id = checked(id)?;
        let options = self.client.options();
        let token = options
            .api_key
            .as_deref()
            .ok_or_else(|| Error::Unauthorized(SIGN_IN.into()))?;
        let mut link = RelayLink::new(self.client.base(), id, token).map_err(Error::Other)?;
        link.headers.extend(options.headers.iter().cloned());
        if let Some(client) = &options.client {
            link.headers.push((nexus_client::CLIENT_HEADER.into(), client.clone()));
        }
        if let Some(agent) = &options.user_agent {
            link.headers.push(("user-agent".into(), agent.clone()));
        }
        Ok(link)
    }

    async fn action(&self, id: &str, action: &'static str) -> Result<()> {
        let id = checked(id)?;
        let path = match action {
            "wake" => {
                self.client
                    .post(&format!("/v1/cloud/machines/{id}/wake"), json!({}))
                    .await
            }
            _ => {
                self.client
                    .post(&format!("/v1/cloud/machines/{id}/sleep"), json!({}))
                    .await
            }
        };
        path.map(|_| ()).map_err(error)
    }

    async fn remove(&self, id: &str) -> Result<()> {
        let id = checked(id)?;
        match self
            .client
            .delete(&format!("/v1/cloud/machines/{id}"))
            .await
            .map_err(error)
        {
            Ok(_) | Err(Error::NotFound) => Ok(()),
            Err(error) => Err(error),
        }
    }

    async fn access(&self, id: &str, public_key: &str) -> Result<SshAccess> {
        let id = checked(id)?;
        let answer = self
            .client
            .post(
                &format!("/v1/cloud/machines/{id}/access"),
                json!({ "publicKey": public_key.trim() }),
            )
            .await
            .map_err(error)?;
        let port = answer
            .get("port")
            .and_then(Value::as_u64)
            .and_then(|p| u16::try_from(p).ok())
            .unwrap_or(22);
        match (text(&answer, "host"), text(&answer, "user"), text(&answer, "hostKey")) {
            (Some(host), Some(user), Some(host_key)) if !host.is_empty() && host_key.starts_with("ssh-") => {
                Ok(SshAccess {
                    host,
                    port,
                    user,
                    host_key,
                })
            }
            _ => Err(Error::Other("Nexus answered no SSH address for the machine.".into())),
        }
    }

    async fn link(&self, id: &str, body: Value) -> Result<String> {
        let id = checked(id)?;
        let answer = self
            .client
            .post(&format!("/v1/cloud/machines/{id}/links"), body)
            .await
            .map_err(error)?;
        text(&answer, "url")
            .filter(|url| url.starts_with("https://") || url.starts_with("http://"))
            .ok_or_else(|| Error::Other("Nexus answered no link.".into()))
    }
}

impl Provider for GatewayCloud {
    /// Gateway makes a machine only for a session (`nexus_cloud::desktop::sessions::start`).
    fn create(&self, _spec: Spec) -> BoxFuture<'_, Result<String>> {
        Box::pin(async { Err(Error::Other(MACHINE_ONLY_FOR_A_SESSION.into())) })
    }

    fn get<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Machine>> {
        Box::pin(async move {
            match self.machine(id).await {
                Ok(machine) => Ok(machine.machine()),
                Err(Error::NotFound) => Ok(Machine {
                    id: id.to_string(),
                    name: String::new(),
                    state: State::Gone,
                    provider_state: "gone".into(),
                    size: None,
                    labels: Default::default(),
                    stopped_at: None,
                    data_expired_at: None,
                }),
                Err(error) => Err(error),
            }
        })
    }

    fn sleep<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<()>> {
        Box::pin(self.action(id, "sleep"))
    }

    fn wake<'a>(&'a self, id: &'a str, _size: Option<Size>) -> BoxFuture<'a, Result<()>> {
        Box::pin(self.action(id, "wake"))
    }

    fn delete<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<()>> {
        Box::pin(self.remove(id))
    }

    fn authorize_ssh<'a>(&'a self, id: &'a str, public_key: &'a str) -> BoxFuture<'a, Result<SshAccess>> {
        Box::pin(self.access(id, public_key))
    }

    fn preview<'a>(&'a self, id: &'a str, port: u16, _public: bool) -> BoxFuture<'a, Result<String>> {
        Box::pin(self.link(id, json!({ "kind": "port", "port": port })))
    }

    fn desktop<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<String>> {
        Box::pin(self.link(id, json!({ "kind": "desktop" })))
    }

    /// Gateway runs no command on the machine: the app reaches it over SSH.
    fn exec<'a>(&'a self, _id: &'a str, _command: &'a str, _timeout: Duration) -> BoxFuture<'a, Result<ExecOutput>> {
        Box::pin(async { Err(Error::Other("Commands go to a cloud machine over SSH.".into())) })
    }

    /// Gateway decides when a machine sleeps (from its host's heartbeat): there is no stop key.
    fn mint_stop_key<'a>(&'a self, _id: &'a str) -> BoxFuture<'a, Result<Option<String>>> {
        Box::pin(async { Ok(None) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_malformed_page_is_not_an_empty_or_final_list() {
        for answer in [
            json!({}),
            json!({"repositories": false}),
            json!({"repositories": [], "nextCursor": 2}),
        ] {
            assert!(OwnRepos::from_json(&answer).is_err());
        }
    }

    #[test]
    fn cloud_starts_keep_codes_that_other_cloud_calls_use_for_control_flow() {
        for (status, code) in [
            (401, "client_revoked"),
            (402, "budget_exceeded"),
            (404, "project_not_found"),
            (409, "snapshot_data_expired"),
        ] {
            let refused = start_error(core(status, code));
            assert_eq!(refused.code(), Some(code));
        }
        assert_eq!(
            Unavailable::of(&start_error(core(401, "client_revoked"))),
            Some(Unavailable::SignedOut)
        );
        assert!(!start_error(core(409, "snapshot_data_expired")).heals());
        let missing = start_error(ClientError::from(CoreError {
            status: 404,
            message: "Not found".into(),
            code: None,
            interval: None,
            details: None,
        }));
        assert!(matches!(missing, Error::Api { status: 404, code, .. } if code.is_empty()));
    }

    #[test]
    fn a_list_in_an_unknown_form_is_an_error_so_a_sync_forgets_no_machine() {
        let row = json!({ "id": "cm_1", "state": "ready" });
        for answer in [json!([row]), json!({ "machines": [row] }), json!({ "data": [row] })] {
            let listed = machines_of(&answer).expect("a list");
            assert_eq!(listed.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["cm_1"]);
        }
        assert!(
            machines_of(&json!({ "machines": [] }))
                .expect("an empty list")
                .is_empty()
        );
        for answer in [
            json!({}),
            json!({ "items": [row] }),
            json!({ "machines": "x" }),
            json!(null),
            json!("ok"),
        ] {
            assert!(
                matches!(machines_of(&answer), Err(Error::Other(_))),
                "{answer} is not a list"
            );
        }
    }

    #[test]
    fn reads_gateway_machines_with_either_time_shape() {
        let machine = GatewayMachine::from_json(&json!({
            "id": "cm_1", "name": "cloud", "provider": "boat", "size": "large", "state": "sleeping", "error": null,
            "createdAt": "2026-11-01T12:00:00Z", "sleepingSince": 1_762_000_000_000_i64,
        }))
        .unwrap_or_else(|| panic!("not read"));
        assert_eq!(machine.created_at, crate::desktop::parse_time("2026-11-01T12:00:00Z"));
        assert_eq!(machine.sleeping_since, Some(1_762_000_000_000));
        assert_eq!(machine.machine().state, State::Sleeping);
        assert_eq!(
            crate::desktop::parse_time(machine.machine().stopped_at.as_deref().unwrap_or_default()),
            Some(1_762_000_000_000)
        );
        assert_eq!(
            GatewayMachine::from_json(&json!({ "id": "cm_2", "state": "something-new" })).map(|m| m.machine().state),
            Some(State::Starting)
        );
        let queued = GatewayMachine::from_json(&json!({
            "id": "cm_3", "sessionId": "t_abc", "title": "Fix the login", "state": "queued",
            "queuedUntil": "2026-11-04T12:00:00Z", "stopReason": null,
        }))
        .unwrap_or_else(|| panic!("not read"));
        assert_eq!(queued.session_id.as_deref(), Some("t_abc"));
        assert_eq!(queued.title.as_deref(), Some("Fix the login"));
        assert_eq!(queued.queued_until, crate::desktop::parse_time("2026-11-04T12:00:00Z"));
        let waiting = queued.machine();
        assert_eq!(waiting.state, State::Creating, "a wait goes on through the queue");
        assert_eq!(waiting.provider_state, "queued");
        assert_eq!(
            GatewayMachine::from_json(&json!({ "id": "cm_4", "state": "sleeping", "stopReason": "resize" }))
                .and_then(|m| m.stop_reason),
            Some("resize".into())
        );
        assert_eq!(queued.host_online, None, "a Gateway before the relay");
        let online = |value: Value| GatewayMachine::from_json(&json!({ "id": "cm_5", "hostOnline": value }));
        assert_eq!(online(json!(true)).and_then(|m| m.host_online), Some(true));
        assert_eq!(online(json!(false)).and_then(|m| m.host_online), Some(false));
        assert_eq!(online(json!(null)).and_then(|m| m.host_online), Some(false));
        assert_eq!(
            GatewayMachine::from_json(&json!({ "id": "../x" })),
            None,
            "an id goes in a path"
        );
    }

    fn core(status: u16, code: &str) -> ClientError {
        ClientError::from(CoreError {
            status,
            message: "raw".into(),
            code: Some(code.into()),
            interval: None,
            details: None,
        })
    }

    #[test]
    fn the_list_says_why_no_machine_can_start() {
        for (answer, unavailable) in [
            (json!({ "machines": [] }), None),
            (json!({ "machines": [], "unavailable": null }), None),
            (json!([]), None),
            (
                json!({ "machines": [], "unavailable": "cloud_not_enabled" }),
                Some(Unavailable::NotEnabled),
            ),
            (
                json!({ "machines": [], "unavailable": "cloud_stopped" }),
                Some(Unavailable::Degraded),
            ),
        ] {
            assert_eq!(list_unavailable(&answer), unavailable, "{answer}");
        }
    }

    #[test]
    fn refusals_say_why_and_keep_the_provider_codes() {
        let unavailable = error(core(503, "cloud_unavailable"));
        assert_eq!(Unavailable::of(&unavailable), Some(Unavailable::Unconfigured));
        assert!(!unavailable.is_retryable(), "no provider account is not a blip");
        // The provider refused Gateway's key: an operator fixes it, so a start stops and says so instead of retrying.
        let refused = error(core(503, "cloud_misconfigured"));
        assert_eq!(Unavailable::of(&refused), Some(Unavailable::Unconfigured));
        assert!(!refused.is_retryable() && !refused.heals(), "{refused:?}");
        assert!(refused.to_string().contains("refused"), "{refused}");
        assert!(!refused.to_string().contains("keeps trying"), "{refused}");
        let role = error(core(403, "forbidden"));
        assert_eq!(Unavailable::of(&role), Some(Unavailable::NotAllowed));
        assert!(role.to_string().contains("role"));
        let not_enabled = error(core(403, "cloud_not_enabled"));
        assert_eq!(
            not_enabled.to_string(),
            "Cloud machines are not turned on for this organization."
        );
        assert_eq!(Unavailable::of(&not_enabled), Some(Unavailable::NotEnabled));
        assert!(!not_enabled.is_retryable());
        assert_eq!(
            Unavailable::of(&error(core(401, "unauthorized"))),
            Some(Unavailable::SignedOut)
        );
        assert_eq!(error(core(404, "not_found")), Error::NotFound);
        assert!(error(core(400, "machine_not_running")).is_retryable());
        let budget = error(core(402, "budget_exceeded"));
        assert_eq!(budget, Error::OverBudget);
        assert!(budget.to_string().contains("over its budget"));
        assert!(!budget.is_retryable(), "a spent budget is not a blip");
        assert_eq!(Unavailable::of(&budget), None, "a running machine still works");
        let trouble = error(core(503, "provider_down"));
        assert!(trouble.is_retryable(), "still retried");
        assert_eq!(Unavailable::of(&trouble), Some(Unavailable::Degraded));
        assert!(trouble.to_string().contains("trouble"));
    }
}
