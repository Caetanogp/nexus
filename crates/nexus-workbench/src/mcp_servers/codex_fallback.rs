//! A skipped Settings override can expose a native server with the same name.

use std::path::Path;

use crate::process::Spawn;

const UNCHECKED: &str = "Codex did not start. Nexus could not check native MCP settings after a launcher failure.";

pub(crate) async fn check(spawn: &Spawn, skipped: &[String]) -> Result<(), String> {
    check_in(spawn, skipped, Path::new("/")).await
}

async fn check_in(spawn: &Spawn, skipped: &[String], root: &Path) -> Result<(), String> {
    if skipped.is_empty() {
        return Ok(());
    }
    let skipped = skipped.to_vec();
    let profile = nexus_local_agents::profile_dir(nexus_agents::Agent::Codex, &|key| {
        let get = |name: &str| {
            spawn
                .env
                .iter()
                .find(|(k, _)| crate::local_provider::same_env_name(k, name))
                .map(|(_, v)| v.clone())
        };
        match key {
            "HOME" => get(key).or_else(|| get("USERPROFILE")),
            _ => get(key),
        }
    })
    .ok_or(UNCHECKED)?;
    let cwd = spawn.cwd.clone();
    let root = root.to_owned();
    for arg in overrides(&spawn.args) {
        let Some((key, _)) = arg.split_once('=') else { continue };
        if key.trim().trim_start_matches(['\"', '\'']).starts_with("mcp_servers") {
            // Codex accepts bare strings. Only parse the value if the key can affect a skipped name.
            let path = format!("{key}=true").parse::<toml::Table>().map_err(|_| UNCHECKED)?;
            let Some(root) = path.get("mcp_servers") else {
                continue;
            };
            if let Some(servers) = root.as_table()
                && !skipped.iter().any(|name| servers.contains_key(name))
            {
                continue;
            }
            check_table(&skipped, arg)?;
        }
    }
    tokio::task::spawn_blocking(move || {
        let cwd = cwd.canonicalize().map_err(|_| UNCHECKED)?;
        #[cfg(unix)]
        check_file(&skipped, &root.join("etc/codex/config.toml"))?;
        check_file(&skipped, &cwd.join(profile).join("config.toml"))?;
        for dir in cwd.ancestors() {
            check_file(&skipped, &dir.join(".codex/config.toml"))?;
            if dir == root {
                break;
            }
        }
        Ok(())
    })
    .await
    .map_err(|_| UNCHECKED)?
}

fn overrides(args: &[String]) -> impl Iterator<Item = &str> {
    let mut args = args.iter().map(String::as_str);
    std::iter::from_fn(move || {
        while let Some(arg) = args.next() {
            if arg == "-c" || arg == "--config" {
                return args.next();
            }
            if let Some(value) = arg.strip_prefix("--config=").or_else(|| arg.strip_prefix("-c")) {
                return Some(value.trim_start_matches('='));
            }
        }
        None
    })
}

fn check_file(skipped: &[String], path: &Path) -> Result<(), String> {
    if let Some(text) = crate::local_provider::read_native_config(path).map_err(|_| UNCHECKED)? {
        check_table(skipped, &text)?;
    }
    Ok(())
}

fn check_table(skipped: &[String], text: &str) -> Result<(), String> {
    let config = text.parse::<toml::Table>().map_err(|_| UNCHECKED)?;
    if let Some(servers) = config.get("mcp_servers") {
        let servers = servers.as_table().ok_or(UNCHECKED)?;
        // A disabled definition only clears its own layer. Another layer can enable the same name.
        if let Some(name) = skipped.iter().find(|name| {
            servers
                .get(*name)
                .is_some_and(|entry| entry.get("enabled").and_then(toml::Value::as_bool) != Some(false))
        }) {
            return Err(format!(
                "Codex did not start. The MCP launcher is unavailable and a native server also uses the name {name}."
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "codex_fallback_tests.rs"]
mod tests;
