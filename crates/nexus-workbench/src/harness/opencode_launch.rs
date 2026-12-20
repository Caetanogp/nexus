//! Startup checks for OpenCode's authenticated app MCP server.

use futures::future::BoxFuture;
use serde_json::Value;

use super::opencode::CONFIG_VAR;
use super::opencode_mcp::app_server_name;
use crate::acp::AppHttpProbe;
use crate::local_provider::{jsonc, read_native_config};
use crate::process::Spawn;

pub(super) fn check<'a>(host: &'a dyn crate::Host, spawn: &'a Spawn) -> BoxFuture<'a, Result<AppHttpProbe, String>> {
    Box::pin(async move {
        let config = spawn.clone();
        let roots = host.opencode_config_roots(&spawn.env);
        nexus_task::spawn_blocking(move || check_app_config(&config, &roots))
            .await
            .map_err(|_| "Nexus skipped its app tools because it could not check the OpenCode config.".to_owned())??;
        super::acp_http::check_http(&probe_spawn(spawn))
            .await
            .ok_or_else(|| crate::acp::app_http_unchecked("OpenCode"))
    })
}

fn probe_spawn(spawn: &Spawn) -> Spawn {
    let mut probe = super::acp_http::probe_spawn(spawn);
    probe.env.retain(|key, _| !key.eq_ignore_ascii_case(CONFIG_VAR));
    probe.env.insert("OPENCODE_DISABLE_PROJECT_CONFIG".into(), "1".into());
    probe.env.insert("OPENCODE_CONFIG_PROJECT_DISABLE".into(), "1".into());
    probe.env.insert("OPENCODE_DISABLE_AUTOUPDATE".into(), "1".into());
    probe.env.insert("OPENCODE_DISABLE_MODELS_FETCH".into(), "1".into());
    probe
}

fn check_config(contents: &str, source: &str) -> Result<(), String> {
    let config = jsonc(contents).ok_or_else(|| {
        format!("Nexus could not read OpenCode's app tool settings because {source} is not valid JSON.")
    })?;
    let mcp = &config["mcp"];
    for name in [mcp, &mcp["servers"]]
        .into_iter()
        .filter_map(Value::as_object)
        .flat_map(|servers| servers.keys())
    {
        if name.contains("{env:") || name.contains("{file:") {
            return Err(format!(
                "Nexus skipped its app tools because {source} uses a variable or file reference as an MCP server name."
            ));
        }
        if app_server_name(name) {
            return Err(format!(
                "Rename {name} in {source} to use Nexus's subsession and terminal tools in OpenCode."
            ));
        }
    }
    Ok(())
}

/// Check server keys in the config files the process can load. File contents stay on the host.
pub(crate) fn check_app_config(spawn: &Spawn, roots: &crate::opencode_config::Roots) -> Result<(), String> {
    let env = &spawn.env;
    if let Some(config) = env.get(CONFIG_VAR).filter(|config| !config.trim().is_empty()) {
        check_config(config, CONFIG_VAR)?;
    }
    for path in crate::opencode_config::files(env, &spawn.cwd, roots).paths {
        let source = || path.display().to_string();
        let contents = read_native_config(&path)
            .map_err(|_| format!("Nexus skipped its app tools because it could not read {}.", source()))?;
        if let Some(contents) = contents {
            check_config(&contents, &source())?;
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
#[path = "opencode_launch_tests.rs"]
mod tests;
