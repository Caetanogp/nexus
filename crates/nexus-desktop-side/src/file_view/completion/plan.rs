//! Uses the local Codex app server and its own ChatGPT account for a single ephemeral turn.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use nexus_workbench::event::SessionAgent;
use nexus_workbench::process::{self, Spawn};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader, Lines, Take};
use tokio::process::{Child, ChildStdin, ChildStdout};

use crate::file_lifetime::Guard;

const MODEL: &str = "gpt-6-luna";
const CHECK_TIMEOUT: Duration = Duration::from_secs(12);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_PROTOCOL_BYTES: u64 = 512 * 1024;

const DISABLED_FEATURES: &[&str] = &[
    "shell_tool",
    "shell_snapshot",
    "hooks",
    "apps",
    "plugins",
    "remote_plugin",
    "multi_agent",
    "computer_use",
    "browser_use",
    "browser_use_external",
    "browser_use_full_cdp_access",
    "in_app_browser",
    "image_generation",
    "sleep_tool",
    "skill_mcp_dependency_install",
    "memories",
    "fast_mode",
    "view_image",
    "goals",
    "tool_suggest",
    "code_mode",
    "code_mode_host",
    "workspace_dependencies",
    "daemon_auto_start",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Problem {
    Auth,
    Missing,
    Policy,
    PolicyUnavailable,
    Configuration,
    Unavailable,
}

impl Problem {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::Auth => "Sign in to Codex with your ChatGPT plan in Settings → Subscriptions.",
            Self::Missing => "Install Codex from Settings → Subscriptions to use AI completions.",
            Self::Policy => "Your organization has subscription access turned off.",
            Self::PolicyUnavailable => "Could not check your organization’s subscription access.",
            Self::Configuration => {
                "Codex could not start with integrations disabled. Check your Codex version and configuration."
            }
            Self::Unavailable => "Could not contact the local Codex app server.",
        }
    }
}

pub(super) struct Abort(pub(super) tokio::task::AbortHandle);

impl Drop for Abort {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Clone)]
pub(super) struct Client {
    program: PathBuf,
    environment: Arc<HashMap<String, String>>,
}

impl Client {
    pub(super) async fn discover() -> Result<Self, Problem> {
        let client = nexus_task::spawn_blocking(|| {
            let mut env = crate::code_run::agent_env();
            let program = nexus_workbench::agent_launch::find(SessionAgent::Codex, &env, &std::env::temp_dir())
                .ok_or(Problem::Missing)?;
            // Keep the CLI's existing account and environment discovery. Credentials and
            // provider overrides for other app features must stay out of this subprocess.
            env.retain(|name, _| child_environment(name));
            Ok(Self {
                program,
                environment: Arc::new(env),
            })
        })
        .await
        .map_err(|_| Problem::Unavailable)??;
        tokio::time::timeout(CHECK_TIMEOUT, async {
            let mut server = client.open()?;
            server.initialize().await
        })
        .await
        .map_err(|_| Problem::Unavailable)??;
        Ok(client)
    }

    fn open(&self) -> Result<Server, Problem> {
        let scratch = tempfile::Builder::new()
            .prefix("nexus-editor-completion-")
            .tempdir()
            .map_err(|_| Problem::Unavailable)?;
        let child = process::spawn(&Spawn {
            program: self.program.clone(),
            args: args(),
            env: (*self.environment).clone(),
            cwd: scratch.path().to_path_buf(),
        })
        .map_err(|_| Problem::Unavailable)?;
        Server::new(child, scratch)
    }

    pub(super) async fn complete(self, prompt: String, valid: Guard) -> Result<Option<String>, Problem> {
        tokio::time::timeout(REQUEST_TIMEOUT, async {
            if !valid() {
                return Ok(None);
            }
            let mut server = self.open()?;
            server.initialize().await?;
            if !valid() {
                return Ok(None);
            }
            server.complete(prompt, &valid).await
        })
        .await
        .map_err(|_| Problem::Unavailable)?
    }
}

fn child_environment(name: &str) -> bool {
    matches!(
        name,
        "PATH"
            | "HOME"
            | "USERPROFILE"
            | "CODEX_HOME"
            | "USER"
            | "LOGNAME"
            | "LANG"
            | "LC_ALL"
            | "SHELL"
            | "TMPDIR"
            | "TMP"
            | "TEMP"
            | "SystemRoot"
            | "SYSTEMROOT"
            | "WINDIR"
            | "COMSPEC"
            | "PATHEXT"
            | "APPDATA"
            | "LOCALAPPDATA"
            | "XDG_CONFIG_HOME"
            | "XDG_DATA_HOME"
            | "XDG_RUNTIME_DIR"
            | "DBUS_SESSION_BUS_ADDRESS"
            | "CODEX_CA_CERTIFICATE"
            | "SSL_CERT_FILE"
            | "SSL_CERT_DIR"
            | "HTTP_PROXY"
            | "HTTPS_PROXY"
            | "NO_PROXY"
            | "http_proxy"
            | "https_proxy"
            | "no_proxy"
    ) || name.starts_with("LC_")
}

fn args() -> Vec<String> {
    let mut args = vec!["app-server".into(), "--listen".into(), "stdio://".into()];
    for config in [
        "model_provider=\"openai\"",
        "mcp_servers={}",
        "web_search=\"disabled\"",
        "project_doc_max_bytes=0",
        "skills.include_instructions=false",
        "skills.bundled.enabled=false",
        "agents.enabled=false",
        "analytics.enabled=false",
        "model_reasoning_effort=\"low\"",
    ] {
        args.extend(["-c".into(), config.into()]);
    }
    for name in DISABLED_FEATURES {
        args.extend(["--disable".into(), (*name).into()]);
    }
    args
}

struct Server {
    child: Child,
    input: ChildStdin,
    lines: Lines<BufReader<Take<ChildStdout>>>,
    scratch: tempfile::TempDir,
}

impl Drop for Server {
    fn drop(&mut self) {
        process::kill(self.child.id());
    }
}

impl Server {
    fn new(mut child: Child, scratch: tempfile::TempDir) -> Result<Self, Problem> {
        let input = child.stdin.take().ok_or(Problem::Unavailable)?;
        let output = child.stdout.take().ok_or(Problem::Unavailable)?;
        if let Some(mut stderr) = child.stderr.take() {
            // Drain protocol diagnostics without putting prompts, credentials or tool output in logs.
            nexus_task::spawn(async move {
                drop(tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await);
            });
        }
        Ok(Self {
            child,
            input,
            lines: BufReader::new(output.take(MAX_PROTOCOL_BYTES)).lines(),
            scratch,
        })
    }

    async fn send(&mut self, message: Value) -> Result<(), Problem> {
        let line = format!("{message}\n");
        self.input
            .write_all(line.as_bytes())
            .await
            .map_err(|_| Problem::Unavailable)?;
        self.input.flush().await.map_err(|_| Problem::Unavailable)
    }

    async fn next(&mut self) -> Result<Value, Problem> {
        loop {
            let line = self
                .lines
                .next_line()
                .await
                .map_err(|_| Problem::Unavailable)?
                .ok_or(Problem::Unavailable)?;
            if let Ok(value) = serde_json::from_str(&line) {
                return Ok(value);
            }
        }
    }

    async fn rpc(&mut self, id: u64, method: &str, params: Value) -> Result<Value, Problem> {
        self.send(json!({ "id": id, "method": method, "params": params }))
            .await?;
        loop {
            let message = self.next().await?;
            if message["id"] == id {
                return message.get("result").cloned().ok_or(Problem::Unavailable);
            }
            if message.get("id").is_some() && message.get("method").is_some() {
                // A local server requesting a tool approval is unexpected for this ephemeral turn.
                return Err(Problem::Configuration);
            }
        }
    }

    async fn initialize(&mut self) -> Result<(), Problem> {
        self.rpc(
            1,
            "initialize",
            json!({
                "clientInfo": { "name": "nexus-editor", "title": "Nexus Editor", "version": env!("CARGO_PKG_VERSION") }
            }),
        )
        .await?;
        self.send(json!({ "method": "initialized" })).await?;
        let result = self.rpc(2, "config/read", json!({ "includeLayers": false })).await?;
        if !isolated(&result["config"]) {
            return Err(Problem::Configuration);
        }
        let account = self.rpc(3, "account/read", json!({ "refreshToken": false })).await?;
        if account["account"]["type"] != "chatgpt" {
            return Err(Problem::Auth);
        }
        Ok(())
    }

    async fn complete(&mut self, prompt: String, valid: &Guard) -> Result<Option<String>, Problem> {
        let thread = self
            .rpc(
                4,
                "thread/start",
                json!({
                    "cwd": self.scratch.path(),
                    "ephemeral": true,
                    "approvalPolicy": "never",
                    "sandbox": "read-only",
                    "modelProvider": "openai",
                    "model": MODEL,
                    "baseInstructions": super::prompt::INSTRUCTIONS,
                    "developerInstructions": "",
                    "serviceName": "nexus-editor"
                }),
            )
            .await?;
        let thread_id = thread["thread"]["id"].as_str().ok_or(Problem::Unavailable)?;
        if thread["thread"]["ephemeral"] != true
            || thread["modelProvider"] != "openai"
            || thread["model"] != MODEL
            || thread["approvalPolicy"] != "never"
            || thread["sandbox"]["type"] != "readOnly"
            || thread["sandbox"]["networkAccess"] != false
            || !thread["instructionSources"].as_array().is_some_and(Vec::is_empty)
        {
            return Err(Problem::Configuration);
        }
        if !valid() {
            return Ok(None);
        }
        let account = self.rpc(5, "account/read", json!({ "refreshToken": false })).await?;
        if account["account"]["type"] != "chatgpt" {
            return Err(Problem::Auth);
        }
        if !valid() {
            return Ok(None);
        }
        self.send(json!({
            "id": 6, "method": "turn/start", "params": {
                "threadId": thread_id,
                "effort": "low",
                "input": [{ "type": "text", "text": prompt, "text_elements": [] }],
                "outputSchema": {
                    "type": "object",
                    "properties": { "insert": { "type": "string" } },
                    "required": ["insert"],
                    "additionalProperties": false
                }
            }
        }))
        .await?;

        let mut answer = None;
        while valid() {
            let event = self.next().await?;
            if event["id"] == 6 && event.get("error").is_some() {
                return Err(Problem::Unavailable);
            }
            if event.get("id").is_some() && event.get("method").is_some() {
                return Err(Problem::Configuration);
            }
            let params = &event["params"];
            if params["threadId"] != thread_id {
                continue;
            }
            match event["method"].as_str() {
                Some("item/completed") if params["item"]["type"] == "agentMessage" => {
                    answer = params["item"]["text"].as_str().map(str::to_string);
                }
                Some("item/started" | "item/completed")
                    if !matches!(
                        params["item"]["type"].as_str(),
                        Some("userMessage" | "agentMessage" | "reasoning" | "plan")
                    ) =>
                {
                    return Err(Problem::Configuration);
                }
                Some("turn/completed") if params["turn"]["status"] == "completed" => return Ok(answer),
                Some("turn/completed") => return Err(Problem::Unavailable),
                _ => {}
            }
        }
        Ok(None)
    }
}

fn isolated(config: &Value) -> bool {
    let servers = &config["mcp_servers"];
    let no_mcp = servers.is_null()
        || servers
            .as_object()
            .is_some_and(|servers| servers.values().all(|server| server["enabled"] == false));
    config["model_provider"] == "openai"
        && config["chatgpt_base_url"]
            .as_str()
            .is_some_and(|url| url.trim_end_matches('/') == "https://chatgpt.com/backend-api")
        && config["openai_base_url"].is_null()
        && config["web_search"] == "disabled"
        && config["project_doc_max_bytes"] == 0
        && no_mcp
        && DISABLED_FEATURES
            .iter()
            .all(|feature| config["features"][*feature] == false)
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
