//! Opens the run's authenticated app server and reports whether the agent found its tools.

use std::sync::atomic::Ordering;

use futures::future::BoxFuture;
use serde_json::Value;

use super::Driver;
use crate::driver::Out;
use crate::event::WbEvent;
use crate::process::Spawn;
use crate::{Host, orchestra};

#[cfg(target_os = "linux")]
use crate::local_acp::tool_grant::{Bound, Pending, Stream};

#[cfg(target_os = "linux")]
pub(super) enum LocalTools {
    Pending(Box<Pending>),
    Bound(Bound),
    Withdrawn,
}

type Prepare = for<'a> fn(&'a dyn Host, &'a Spawn) -> BoxFuture<'a, Result<super::AppHttpProbe, String>>;

/// Launch and protocol settings for an ACP agent that receives the app's HTTP server.
#[derive(Debug)]
pub struct AppHttp {
    pub(crate) prepare: Prepare,
    /// Decide from the advertised capability and build version on both ACP initialize requests.
    pub(crate) supports: fn(bool, Option<&str>) -> bool,
    /// Limits app toolsets for this launch.
    pub(crate) tool_access: fn(&Spawn) -> orchestra::AppToolAccess,
    pub(crate) shell_aliases: &'static [&'static str],
    pub(crate) shell: &'static str,
    /// An agent whose shell is disabled in its spawn config must restart if the live probe disagrees.
    pub(crate) shell_disabled_at_launch: bool,
    /// Some agents discover MCP tools after replying to the opening request.
    pub(crate) discovery_notification: Option<fn(&str, &Value) -> Option<AppDiscovery>>,
}

pub(crate) enum AppDiscovery {
    Ready,
    Unavailable,
}

pub(crate) fn requires_http_advertisement(advertised: bool, _: Option<&str>) -> bool {
    advertised
}

pub(crate) fn advertises_http(result: &Value) -> bool {
    result.pointer("/agentCapabilities/mcpCapabilities/http") == Some(&Value::Bool(true))
}

pub(crate) fn app_http_unavailable(agent: &str, access: orchestra::AppToolAccess) -> String {
    use orchestra::AppToolAccess;

    let tools = match access {
        AppToolAccess::Full => "subsession and terminal tools",
        AppToolAccess::NoTerminal => "subsession tools",
        AppToolAccess::ReportOnly => "subsession reports",
    };
    format!("This {agent} version cannot take Nexus's {tools}. Update {agent} to use them.")
}

pub(crate) fn app_http_unchecked(agent: &str) -> String {
    format!(
        "Nexus could not check {agent} this time. This session uses {agent}'s shell. Nexus will try again at the next start."
    )
}

impl Driver {
    #[cfg(target_os = "linux")]
    pub(crate) fn local_tools(&mut self, pending: Box<Pending>) {
        self.local_tools = Some(LocalTools::Pending(pending));
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn pending_local_tools(&self) -> bool {
        matches!(&self.local_tools, Some(LocalTools::Pending(_)))
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn revoke_local_tools(&mut self) {
        match &self.local_tools {
            Some(LocalTools::Bound(bound)) => bound.revoke(),
            Some(LocalTools::Pending(_)) => self.local_tools = Some(LocalTools::Withdrawn),
            Some(LocalTools::Withdrawn) | None => (),
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn redact_local_frame(&mut self, message: &mut Value) {
        if !matches!(&self.local_tools, Some(LocalTools::Bound(_))) {
            return;
        }
        let eligible = message["method"] == "session/update"
            && message["jsonrpc"] == "2.0"
            && message.get("id").is_none()
            && message.get("result").is_none()
            && message.get("error").is_none()
            && !self.loading
            && self.prompt_state != super::PromptState::Idle
            && self.matches_session(&message["params"]);
        let echo = self.running && self.prompted.is_some();
        if let Some(LocalTools::Bound(bound)) = &mut self.local_tools
            && let Some(tail) = bound.redact_frame(message, eligible, echo)
        {
            self.append_public_tail(tail);
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn flush_local_public_tail(&mut self) {
        if let Some(LocalTools::Bound(bound)) = &mut self.local_tools
            && let Some(tail) = bound.public_tail()
        {
            self.append_public_tail(tail);
        }
    }

    #[cfg(target_os = "linux")]
    fn append_public_tail(&mut self, (stream, tail): (Stream, &'static str)) {
        let block = match stream {
            Stream::Message => &mut self.text,
            Stream::Thought => &mut self.thought,
            Stream::Echo => return,
        };
        if let Some((_, text)) = block {
            text.push_str(tail);
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn local_echo_already_taken(&self) -> bool {
        matches!(&self.local_tools, Some(LocalTools::Bound(_))) && self.prompted.is_none()
    }

    #[cfg(target_os = "linux")]
    pub(super) fn finish_local_echo(&mut self) {
        if let Some(LocalTools::Bound(bound)) = &mut self.local_tools
            && let Some(tail) = bound.finish_echo()
            && let Some(echo) = &mut self.echo
        {
            echo.push_str(tail);
        }
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn finish_local_redaction(&mut self) {
        let Some(LocalTools::Bound(bound)) = &mut self.local_tools else {
            return;
        };
        if let Some((stream, text)) = bound.finish_agent() {
            match stream {
                Stream::Message if self.text.is_none() => self.text = Some((self.block("text"), String::new())),
                Stream::Thought if self.thought.is_none() => {
                    self.thought = Some((self.block("thought"), String::new()))
                }
                Stream::Message | Stream::Thought | Stream::Echo => (),
            }
            self.append_public_tail((stream, text));
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn discard_local_echo(&mut self) {
        if let Some(LocalTools::Bound(bound)) = &mut self.local_tools {
            bound.finish_echo();
            self.echo = None;
        }
    }

    pub(super) fn initialize_app_http(&mut self, result: &Value) -> Vec<Out> {
        let http = advertises_http(result);
        #[cfg(target_os = "linux")]
        if matches!(&self.local_tools, Some(LocalTools::Withdrawn)) {
            return self.reject_generic_run("The local ACP connection ended before Nexus could grant tools.");
        }
        #[cfg(target_os = "linux")]
        if self.pending_local_tools()
            && let Some(LocalTools::Pending(pending)) = self.local_tools.take()
        {
            if !http {
                return self.reject_generic_run("This agent does not advertise authenticated ACP HTTP MCP support. Turn off Nexus tools or choose a compatible agent.");
            }
            return match pending.activate() {
                Ok((bound, servers)) => {
                    self.local_tools = Some(LocalTools::Bound(bound));
                    self.mcp.servers = servers;
                    vec![self.open_session()]
                }
                Err(error) => self.reject_generic_run(&error),
            };
        }
        if let Some(probe) = &self.app_http_capability
            && (probe.supported != http || probe.version != self.version)
        {
            probe.stale.store(true, Ordering::Relaxed);
        }
        let Some((_, app)) = self.mcp.app_servers.session_tools.zip(self.profile.app_http) else {
            return vec![self.open_session()];
        };
        if !(app.supports)(http, self.version.as_deref()) {
            let text = app_http_unavailable(&self.profile.name, self.mcp.app_servers.tool_access);
            if app.shell_disabled_at_launch {
                let mut out = vec![Out::AppToolsUnavailable];
                out.extend(Self::fail(text));
                return out;
            }
            self.mcp.app_servers.session_tools = None;
            self.mcp.servers.retain(|server| server["name"] != orchestra::SERVER);
            return vec![
                Out::AppToolsUnavailable,
                Out::Event(WbEvent::Notice { text }),
                self.open_session(),
            ];
        }
        vec![self.open_session()]
    }

    pub(super) fn app_discovery_opened(&mut self) -> Option<Out> {
        let app = self.profile.app_http?;
        if app.discovery_notification.is_none() {
            return self.app_discovery_notice();
        }
        let (session, status) = self.early_app_discovery.take()?;
        if self.session.as_deref() == Some(session.as_str()) {
            return self.apply_app_discovery(status);
        }
        None
    }

    pub(super) fn app_discovery_update(&mut self, method: &str, params: &Value) -> Option<Out> {
        self.app_http_discovery.as_ref()?;
        let status = (self.profile.app_http?.discovery_notification?)(method, params)?;
        let session = params["sessionId"].as_str()?;
        match self.session.as_deref() {
            Some(current) if current == session => self.apply_app_discovery(status),
            Some(_) => None,
            None => {
                self.early_app_discovery = Some((session.to_owned(), status));
                None
            }
        }
    }

    fn apply_app_discovery(&mut self, status: AppDiscovery) -> Option<Out> {
        match status {
            AppDiscovery::Ready => {
                self.app_http_discovery.take();
                None
            }
            AppDiscovery::Unavailable => self.app_discovery_notice(),
        }
    }

    fn app_discovery_notice(&mut self) -> Option<Out> {
        let app = self.profile.app_http?;
        let tools = self.mcp.app_servers.session_tools?;
        if self.app_http_discovery.take()?.load(Ordering::Acquire) {
            return None;
        }
        let agent = &self.profile.name;
        let shell = app.shell;
        let status = if tools.terminal && app.shell_disabled_at_launch {
            format!(
                "The shared Terminal tab still works for your commands. {agent}'s {shell} tool is disabled for this run."
            )
        } else {
            format!("{agent} can still run commands in its own shell.")
        };
        Some(Out::Event(WbEvent::Notice {
            text: format!("{agent} has not connected to Nexus's app tools. {status}"),
        }))
    }
}
