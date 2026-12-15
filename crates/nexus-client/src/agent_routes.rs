//! Gateway's routes for the coding agents a person runs through Nexus: which agents the person may use, and the
//! agent sessions the organization has run.
//!
//! Not [`crate::agents`], which is how `nexus claude` and `nexus codex` launch. Each path is named once here. The
//! caller sends the call with its own transport and reads the answer as it always did.

use crate::url::enc;

/// `GET` and `PUT`: which coding agents the organization lets this person use.
pub const ACCESS: &str = "/v1/agents/access";
/// `GET`: the agent sessions the organization has run, newest first.
pub const SESSIONS: &str = "/v1/agents/sessions";

/// `GET`: the sessions an Assistant conversation started.
pub fn conversation_children(conversation: &str) -> String {
    format!("/v1/agents/conversations/{}/children", enc(conversation))
}

/// The OTLP logs endpoint for one subscription session.
pub fn session_usage(session: &str) -> String {
    format!("{SESSIONS}/{}/usage", enc(session))
}

/// `POST`: the coding agent's own key for one agent session, in place of the person's sign-in. Gateway answers
/// `{ "token", "expiresAt", "chatCompletions"? }`. The key reaches only that session's model calls and usage report,
/// and Gateway's OpenAI-compatible chat route too when `chatCompletions` is `true` ([`CHAT_COMPLETIONS`]).
pub fn agent_session_token(session: &str) -> String {
    format!("/v1/agents/sessions/{}/token", enc(session))
}

/// The field of an [`agent_session_token`] answer that says whether the key also reaches Gateway's OpenAI-compatible
/// chat route (`POST /v1/chat/completions`), which OpenCode's provider calls. Only `true` counts: a Gateway that
/// answers `false`, or names no such field, keeps that route to the launch's own key.
pub const CHAT_COMPLETIONS: &str = "chatCompletions";

/// The prefix of the key [`agent_session_token`] answers with.
pub const AGENT_SESSION_TOKEN_PREFIX: &str = "nxa_";

/// The key in an [`agent_session_token`] answer. `None` for any other answer.
pub fn agent_session_key(answer: Option<&serde_json::Value>) -> Option<String> {
    answer
        .and_then(|answer| answer.get("token"))
        .and_then(serde_json::Value::as_str)
        .filter(|token| token.starts_with(AGENT_SESSION_TOKEN_PREFIX) && token.len() > AGENT_SESSION_TOKEN_PREFIX.len())
        .map(String::from)
}

/// The Nexus key an agent's launch puts in its environment ([`AgentKey::key`]). Its `Debug` names the kind only.
#[derive(Clone, PartialEq, Eq)]
pub enum AgentKey {
    /// The agent's own key for its session ([`agent_session_token`]).
    Session(String),
    /// The launch's own key (the sign-in's, or a cloud machine's): this Gateway mints no session key for it
    /// ([`mint_result`]), or the agent calls routes a session key does not reach ([`key_without_session`],
    /// [`mint_result_for`]).
    SignIn,
    /// No key: the agent runs only on its own login and sends Nexus no usage.
    None,
}

impl std::fmt::Debug for AgentKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            AgentKey::Session(_) => "AgentKey::Session(..)",
            AgentKey::SignIn => "AgentKey::SignIn",
            AgentKey::None => "AgentKey::None",
        })
    }
}

impl AgentKey {
    /// The key for the launch: the session's, `sign_in`, or empty.
    pub fn key<'a>(&'a self, sign_in: &'a str) -> &'a str {
        match self {
            AgentKey::Session(key) => key,
            AgentKey::SignIn => sign_in,
            AgentKey::None => "",
        }
    }

    /// The session's own key, when the launch runs on one.
    pub fn session(&self) -> Option<&str> {
        match self {
            AgentKey::Session(key) => Some(key),
            AgentKey::SignIn | AgentKey::None => None,
        }
    }
}

/// The key `agent` on `route` runs on without a session key; `None` when it runs on one, which the launch asks
/// Gateway for ([`mint_result_for`]).
pub fn key_without_session(agent: crate::agent_entries::Agent, route: crate::agents::Route) -> Option<AgentKey> {
    use crate::agent_entries::Agent;
    use crate::agents::Route;
    match (agent, route) {
        // The key reaches their provider's API and the session's usage route, all they call with it.
        (Agent::Claude | Agent::Codex, _) => None,
        // OpenCode's provider calls Gateway's OpenAI-compatible chat route: it runs on the session key only where
        // Gateway's answer says the key reaches that route ([`CHAT_COMPLETIONS`], [`mint_result_for`]).
        (Agent::Opencode, Route::Gateway) => None,
        // On their own login they take no Nexus key.
        (Agent::Opencode, Route::Subscription) | (Agent::Antigravity | Agent::Grok, _) => Some(AgentKey::None),
    }
}

/// Whether `agent` calls Gateway's OpenAI-compatible chat route with its key ([`CHAT_COMPLETIONS`]).
fn calls_chat_completions(agent: crate::agent_entries::Agent) -> bool {
    agent == crate::agent_entries::Agent::Opencode
}

/// The code of the 403 a cloud machine's own key gets on a route outside its machine's reach.
pub const MACHINE_TOKEN_SCOPE: &str = "machine_token_scope";

/// What Gateway's answer to [`agent_session_token`] means for the launch ([`mint_result`]). It holds no key, so a
/// launch can log it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mint {
    /// An `nxa_` key: the agent runs on it.
    Minted,
    /// A route Gateway does not offer (404 or 405, [`crate::Error::is_not_offered`]): session keys are off there. The
    /// launch's own key, as before.
    NotOffered,
    /// An `nxa_` key that does not reach a route the agent calls: OpenCode's chat route, on a Gateway whose answer does
    /// not say `chatCompletions: true` ([`CHAT_COMPLETIONS`]). The launch's own key, as before, quietly.
    NotReached,
    /// 403 [`MACHINE_TOKEN_SCOPE`]: a cloud machine's key may not mint one. The launch's own key (the machine's).
    MachineScope,
    /// Any other 4xx but 429: Gateway refused this key. The launch's own key.
    Refused { status: u16, code: Option<String> },
    /// A 429 (Gateway's rate limit, still refused after the client's retries), a 5xx, a transport failure
    /// (unreachable, timeout, a body that is not JSON), or an answer without an `nxa_` key: the launch stops, so the
    /// agent never starts on the launch's own key in place of a session key. A 429 would put its model calls on the
    /// very key that is over the limit.
    Failed(String),
}

impl Mint {
    /// The warning a launch that keeps its own key logs; `None` when there is nothing to say.
    pub fn warning(&self) -> Option<String> {
        match self {
            Mint::Minted | Mint::NotOffered | Mint::NotReached | Mint::Failed(_) => None,
            Mint::MachineScope => Some(format!(
                "a cloud machine may not mint the agent's session key (403 {MACHINE_TOKEN_SCOPE}); the agent runs on the machine's own sign-in"
            )),
            Mint::Refused { status, code } => Some(format!(
                "Nexus Gateway refused the agent's session key (HTTP {status}{}); the agent runs on the launch's own sign-in",
                code.as_deref().map(|code| format!(" {code}")).unwrap_or_default()
            )),
        }
    }
}

/// Gateway's answer to [`agent_session_token`] read ([`Mint`]), and the key the launch runs on. A [`Mint::Failed`]
/// launch does not start, and its key is [`AgentKey::None`].
pub fn mint_result(answer: Result<serde_json::Value, crate::Error>) -> (Mint, AgentKey) {
    use crate::Error;
    match answer {
        Ok(answer) => match agent_session_key(Some(&answer)) {
            Some(key) => (Mint::Minted, AgentKey::Session(key)),
            None => (
                Mint::Failed("Nexus Gateway answered without the agent's session key.".into()),
                AgentKey::None,
            ),
        },
        Err(error) if error.is_not_offered() => (Mint::NotOffered, AgentKey::SignIn),
        Err(Error::Core(error)) if error.status == 403 && error.code.as_deref() == Some(MACHINE_TOKEN_SCOPE) => {
            (Mint::MachineScope, AgentKey::SignIn)
        }
        Err(Error::Core(error)) if error.status == 429 => (
            Mint::Failed(format!(
                "Nexus Gateway did not issue the agent's session key: {}",
                error.rate_limited_message().unwrap_or_default()
            )),
            AgentKey::None,
        ),
        Err(Error::Core(error)) if (400..500).contains(&error.status) => (
            Mint::Refused {
                status: error.status,
                code: error.code,
            },
            AgentKey::SignIn,
        ),
        Err(error) => (
            Mint::Failed(format!("Nexus Gateway did not issue the agent's session key: {error}")),
            AgentKey::None,
        ),
    }
}

/// Applies the mint result on a cloud machine. A refused mint stops the launch.
pub fn mint_result_on_cloud_machine(
    agent: crate::agent_entries::Agent,
    answer: Result<serde_json::Value, crate::Error>,
) -> (Mint, AgentKey) {
    // Gateway uses the same not_found code for a disabled route and a missing agent session.
    let resource_missing = matches!(
        &answer,
        Err(crate::Error::Core(error))
            if error.status == 404
                && !matches!(error.message.as_str(), "no such endpoint" | "HTTP 404")
                && !error.message.eq_ignore_ascii_case("not found")
    );
    let result = mint_result_for(agent, answer);
    let status = match result.0 {
        Mint::MachineScope => 403,
        Mint::Refused { status, .. } => status,
        Mint::NotOffered if resource_missing => 404,
        _ => return result,
    };
    (
        Mint::Failed(format!(
            "Nexus Gateway refused the session key for this cloud machine (HTTP {status}). Start a local session or ask your administrator to check session token access."
        )),
        AgentKey::None,
    )
}

/// How long a session's agent link lives at most, should its server end without unlinking it.
pub const SESSION_LINK_HOURS: u64 = nexus_credentials::agent_link::MAX_HOURS;

/// `POST /v1/agent-links`'s body for a session's agent link labelled `label`: `connectors.use` only, since whether it
/// may write is its person's setting and the organization's allowlist, never the link's grant. A session link
/// is deleted when it ends, and lives at most [`SESSION_LINK_HOURS`].
pub fn session_link_body(label: &str) -> serde_json::Value {
    let expires = std::time::SystemTime::now() + std::time::Duration::from_secs(SESSION_LINK_HOURS * 3600);
    serde_json::json!({
        "agent": "nexus-mcp",
        "label": label,
        "grant": ["connectors.use"],
        "expiresAt": crate::local_sessions::iso(expires),
        "session": true,
    })
}

/// The id and token in `POST /v1/agent-links`'s answer.
pub fn session_link_of(answer: &serde_json::Value) -> Option<(String, String)> {
    Some((
        answer["id"].as_str()?.to_string(),
        answer["token"].as_str()?.to_string(),
    ))
}

/// `POST`: the agent's tools key: what Nexus's own agent, the built-in `nexus` MCP server and a cloud machine's `nexus`
/// CLI run on, in place of the launch's own key. Gateway answers `{ "token", "expiresAt", "tools": true, "routes" }`.
/// The key names the cloud session the request names ([`tools_token_body`]), or no session. It reaches only the tool
/// routes Gateway lists: pages, design systems, connector reads, who it is, the organization's settings, and model
/// calls on no session. A connector change goes as the session's
/// agent link, which the key makes itself: Gateway lets it make only that link (`connectors.use`, a session link) and
/// end only the links it made.
pub const AGENT_TOOLS_TOKEN_PATH: &str = "/v1/agents/tools-token";

/// The key in an [`AGENT_TOOLS_TOKEN_PATH`] answer, when Gateway says it carries the tools grant (`tools: true`). `None`
/// for any other answer.
pub fn agent_tools_key(answer: Option<&serde_json::Value>) -> Option<String> {
    let answer = answer.filter(|answer| answer.get("tools") == Some(&serde_json::Value::Bool(true)))?;
    agent_session_key(Some(answer))
}

/// The body of an [`AGENT_TOOLS_TOKEN_PATH`] request. `session` is the cloud session (`cs_...`) the agent runs in: the
/// key then names it. `None` (or an id that is not a cloud session's) asks for a key that names no session.
pub fn tools_token_body(session: Option<&str>) -> serde_json::Value {
    match session.filter(|session| crate::sessions::valid_id(session)) {
        Some(session) => serde_json::json!({ "session": session }),
        None => serde_json::json!({}),
    }
}

/// The cloud session an [`AGENT_TOOLS_TOKEN_PATH`] answer says its key names. `None` when the answer names none: the
/// request named none, or an older Gateway ignored it.
pub fn tools_key_session(answer: &serde_json::Value) -> Option<String> {
    answer
        .get("session")
        .and_then(serde_json::Value::as_str)
        .filter(|session| !session.is_empty())
        .map(String::from)
}

/// [`tools_mint_result`] for a request that named `session`. When the request named a session, an answer that names
/// another session stops the launch. A request that named none reads the answer as [`tools_mint_result`] does.
pub fn tools_mint_result_for(
    session: Option<&str>,
    answer: Result<serde_json::Value, crate::Error>,
) -> (Mint, Option<String>) {
    let named = answer.as_ref().ok().and_then(tools_key_session);
    if let (Some(session), Some(named)) = (session, named.as_deref())
        && session != named
    {
        return (
            Mint::Failed("Nexus Gateway answered with a tools key for another session.".into()),
            None,
        );
    }
    tools_mint_result(answer)
}

/// [`tools_mint_result_for`] on a cloud machine. A refused key stops the launch, as a refused session key does
/// ([`mint_result_on_cloud_machine`]). A route that is not offered (Gateway's `NEXUS_AGENT_TOOLS_TOKENS` off, its
/// default) keeps the launch's own key, as [`mint_result_on_cloud_machine`] keeps it for a session key: otherwise
/// Nexus's agent stops on every cloud machine of a Gateway that has not turned the route on.
pub fn tools_mint_result_on_cloud_machine(
    session: Option<&str>,
    answer: Result<serde_json::Value, crate::Error>,
) -> (Mint, Option<String>) {
    let result = tools_mint_result_for(session, answer);
    let why = match &result.0 {
        Mint::MachineScope => "HTTP 403".to_string(),
        Mint::Refused { status, .. } => format!("HTTP {status}"),
        Mint::Minted | Mint::NotOffered | Mint::NotReached | Mint::Failed(_) => return result,
    };
    (
        Mint::Failed(format!(
            "Nexus Gateway did not issue the agent's tools key for this cloud machine ({why}). Start a local session or ask your administrator to check tools token access."
        )),
        None,
    )
}

/// Gateway's answer to [`AGENT_TOOLS_TOKEN_PATH`] read, as [`mint_result`] reads a session key's: the tools key, `None`
/// when the launch keeps its own key (the route is not offered, or Gateway refused this key with a 4xx), and
/// [`Mint::Failed`] when the launch stops (a 5xx, a transport failure, or an answer without a tools key).
pub fn tools_mint_result(answer: Result<serde_json::Value, crate::Error>) -> (Mint, Option<String>) {
    use crate::Error;
    match answer {
        Ok(answer) => match agent_tools_key(Some(&answer)) {
            Some(key) => (Mint::Minted, Some(key)),
            None => (
                Mint::Failed("Nexus Gateway answered without the agent's tools key.".into()),
                None,
            ),
        },
        Err(error) if error.is_not_offered() => (Mint::NotOffered, None),
        Err(Error::Core(error)) if error.status == 403 && error.code.as_deref() == Some(MACHINE_TOKEN_SCOPE) => {
            (Mint::MachineScope, None)
        }
        Err(Error::Core(error)) if (400..500).contains(&error.status) => (
            Mint::Refused {
                status: error.status,
                code: error.code,
            },
            None,
        ),
        Err(error) => (
            Mint::Failed(format!("Nexus Gateway did not issue the agent's tools key: {error}")),
            None,
        ),
    }
}

/// The warning a launch that keeps its own key for the tools logs ([`tools_mint_result`]); `None` when there is
/// nothing to say.
pub fn tools_warning(mint: &Mint) -> Option<String> {
    match mint {
        Mint::Minted | Mint::NotOffered | Mint::NotReached | Mint::Failed(_) => None,
        Mint::MachineScope => Some(format!(
            "a cloud machine may not mint the agent's tools key (403 {MACHINE_TOKEN_SCOPE}); the tools run on the machine's own sign-in"
        )),
        Mint::Refused { status, code } => Some(format!(
            "Nexus Gateway refused the agent's tools key (HTTP {status}{}); the tools run on the launch's own sign-in",
            code.as_deref().map(|code| format!(" {code}")).unwrap_or_default()
        )),
    }
}

/// [`mint_result`] for `agent`: a minted key that does not reach a route the agent calls with it (OpenCode's chat
/// route, unless the answer says `chatCompletions: true`) is [`Mint::NotReached`], and the launch keeps its own key, so
/// the agent never starts on a key its model calls would be refused with. Every other answer reads as [`mint_result`]
/// reads it.
pub fn mint_result_for(
    agent: crate::agent_entries::Agent,
    answer: Result<serde_json::Value, crate::Error>,
) -> (Mint, AgentKey) {
    let chat = answer
        .as_ref()
        .is_ok_and(|answer| answer.get(CHAT_COMPLETIONS) == Some(&serde_json::Value::Bool(true)));
    match mint_result(answer) {
        (Mint::Minted, _) if calls_chat_completions(agent) && !chat => (Mint::NotReached, AgentKey::SignIn),
        read => read,
    }
}

/// `POST`: starts a cloud session. `GET`: the person's cloud sessions.
pub const CLOUD_SESSIONS: &str = "/v1/sessions";

/// `GET`: one cloud session.
pub fn session(session: &str) -> String {
    format!("/v1/sessions/{}", enc(session))
}

/// `GET`: a page of a cloud machine's stored events for one thread (`after`, `before`, `limit`).
pub fn cloud_history_events(machine: &str, thread: &str) -> String {
    format!("/v1/cloud/machines/{}/history/{}/events", enc(machine), enc(thread))
}

/// `POST`: stops a session.
pub fn session_stop(session: &str) -> String {
    format!("/v1/sessions/{}/stop", enc(session))
}

/// `POST` `{ "text" }`: a message to a session.
pub fn session_messages(session: &str) -> String {
    format!("/v1/sessions/{}/messages", enc(session))
}

/// `POST` `{ "requestId", "decision", "message"? }`: the person's answer to a session's open prompt, as its child
/// card relays it.
pub fn session_approvals(session: &str) -> String {
    format!("/v1/sessions/{}/approvals", enc(session))
}

/// `POST`: the person takes over a session their Assistant conversation started; the conversation relays none of
/// its prompts until they hand it back.
pub fn session_take_over(session: &str) -> String {
    format!("/v1/sessions/{}/take-over", enc(session))
}

/// `POST`: hands a session the person took over back to their Assistant conversation.
pub fn session_hand_back(session: &str) -> String {
    format!("/v1/sessions/{}/hand-back", enc(session))
}

#[cfg(test)]
#[path = "agent_routes_tests.rs"]
mod tests;
