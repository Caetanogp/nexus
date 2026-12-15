//! Starts a coding agent with a Gateway session and the tools its host can supply.

use std::collections::HashMap;
use std::future::Future;
use std::path::Path;
use std::sync::RwLock;

use nexus_agents::Agent;
use nexus_client::Client;
use nexus_client::agent_routes::AgentKey;
use nexus_client::agent_setup::codex_web_search;
use nexus_client::agents::{LaunchOptions, Route};

use super::{AutoContext, Catalog, OpenedSession, SessionKeyPolicy, launch, load_catalog, open_session};
use crate::event::{SessionAttribution, Via};
use crate::mcp_servers::SessionMcp;
use crate::process::Spawn;
use crate::provider::SessionFacts;
use crate::{Launch, LaunchRequest};

/// Each host configures its own tools after Gateway opens the session.
pub enum Placement<F> {
    Desktop { usage_data: bool, configure: F },
    Cloud { configure: F },
    Headless { configure: F },
    CliServe { configure: F },
}

/// The host's environment and MCP configuration for this session.
#[derive(Default)]
pub struct HostSetup {
    pub args: Vec<String>,
    pub env: HashMap<String, String>,
    pub configured_mcp: Option<Vec<String>>,
    pub session_mcp: SessionMcp,
}

pub struct Start<'a> {
    pub client: &'a Client,
    pub gateway: &'a str,
    pub token: &'a str,
    pub data: &'a Path,
    pub program: &'a Path,
    pub request: &'a LaunchRequest,
    pub launch_env: HashMap<String, String>,
    pub launch_home: Option<&'a str>,
    pub auto: Option<AutoContext<'a>>,
    pub prices: &'a RwLock<Catalog>,
}

impl Start<'_> {
    pub async fn run<F, Setup>(
        self,
        placement: Placement<F>,
        before_refresh: impl FnOnce(&AgentKey, &HashMap<String, String>),
    ) -> Result<Launch, String>
    where
        F: FnOnce(String, Vec<String>) -> Setup,
        Setup: Future<Output = Result<HostSetup, String>>,
    {
        let request = self.request;
        crate::local_acp::require_builtin(request.agent)?;
        let agent = request
            .agent
            .coding()
            .ok_or_else(|| "This agent has no coding harness.".to_string())?;
        let route = if request.via == Via::Subscription {
            Route::Subscription
        } else {
            Route::Gateway
        };
        let session_key_policy = match &placement {
            Placement::Cloud { .. } => SessionKeyPolicy::CloudMachine,
            Placement::Desktop { .. } | Placement::Headless { .. } | Placement::CliServe { .. } => {
                SessionKeyPolicy::Local
            }
        };
        let (configure, usage_data, check_web_search, opencode_catalog) = match placement {
            Placement::Desktop { usage_data, configure } => (configure, usage_data, true, true),
            // The cloud host has no usage-data consent setting.
            Placement::Cloud { configure } => (configure, false, true, true),
            Placement::Headless { configure } => (configure, false, false, true),
            Placement::CliServe { configure } => (configure, false, false, false),
        };
        let OpenedSession {
            session_id,
            model,
            team,
            access,
            args,
            agent_token,
        } = open_session(
            self.client,
            request,
            self.program,
            self.launch_env,
            self.launch_home,
            self.auto,
            &SessionFacts {
                usage_data,
                session_key_policy,
            },
        )
        .await?;
        let HostSetup {
            args,
            env,
            configured_mcp,
            session_mcp,
        } = configure(session_id.clone(), args).await?;

        let web_search = check_web_search && codex_web_search(self.client, agent, route).await;
        let catalog = if opencode_catalog && agent == Agent::Opencode && route == Route::Gateway {
            crate::opencode_catalog::gateway_catalog(self.client, self.data).await
        } else {
            None
        };
        // OpenCode takes its model from its injected config. Other harnesses receive an explicit model in their args.
        let launch_model = model_for_launch(agent, request.model.as_deref(), model.as_deref());
        let (args, env) = launch(
            agent,
            self.program,
            self.data,
            LaunchOptions {
                core_url: self.gateway,
                api_key: agent_token.key(self.token),
                session_id: &session_id,
                team: team.as_deref(),
                model: launch_model,
                route,
                model_catalog: catalog.as_deref(),
                web_search,
                args,
                env,
            },
        )
        .await;
        before_refresh(&agent_token, &env);
        let catalog = load_catalog(self.client).await;
        if !catalog.is_empty()
            && let Ok(mut known) = self.prices.write()
        {
            *known = catalog;
        }

        Ok(Launch {
            attribution: Some(SessionAttribution {
                gateway: crate::connection::gateway_origin(self.gateway),
                organization: request
                    .scope
                    .as_str()
                    .split_once('|')
                    .map(|(_, org)| org.to_string())
                    .filter(|org| !org.is_empty()),
                team,
                access,
                configured_mcp,
            }),
            spawn: Spawn {
                program: self.program.to_path_buf(),
                args,
                env,
                cwd: request.cwd.clone(),
            },
            subscription_usage: crate::subscription_usage::Reporter::for_session(
                self.client,
                request.agent,
                request.via,
                &session_id,
            ),
            nexus_session: Some(session_id),
            local_run: None,
            local_provider: None,
            model,
            session_mcp,
        })
    }
}

fn model_for_launch<'a>(agent: Agent, requested: Option<&str>, resolved: Option<&'a str>) -> Option<&'a str> {
    if requested.is_some() && agent != Agent::Opencode {
        None
    } else {
        resolved
    }
}

#[cfg(all(test, unix))]
#[path = "gateway_tests.rs"]
mod tests;
