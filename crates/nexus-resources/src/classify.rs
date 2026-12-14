//! Sorts processes into roles. Plain functions over [`Facts`], so the rules run in tests without a process table.

use std::collections::HashMap;

use crate::model::Role;

/// What the classifier needs to know about one process.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub pid: u32,
    pub ppid: u32,
    /// The kernel's short name (`/proc/<pid>/comm`), at most 15 bytes.
    pub comm: String,
    /// The file name of the program's first argument, which a script interpreter's comm hides.
    pub program: String,
    /// The arguments after the program, as far as the classifier needs them.
    pub args: Vec<String>,
    /// The `NEXUS_SESSION_ID` in its environment.
    pub session: Option<String>,
}

/// Coding agents' harnesses, by program name.
const HARNESSES: &[&str] = &[
    "claude",
    "codex",
    "opencode",
    "gemini",
    "agy",
    "antigravity",
    "grok",
    "amp",
    "droid",
    "qwen",
    "goose",
    "aider",
    "crush",
    "kiro-cli",
];

/// Native build tools, by program name. JavaScript bundlers count as tools.
const BUILD_TOOLS: &[&str] = &[
    "cargo",
    "rustc",
    "rustdoc",
    "clippy-driver",
    "cargo-clippy",
    "cargo-nextest",
    "sccache",
    "cc",
    "c++",
    "gcc",
    "g++",
    "cc1",
    "cc1plus",
    "collect2",
    "clang",
    "clang++",
    "ld",
    "ld.bfd",
    "ld.gold",
    "ld.lld",
    "ld.mold",
    "lld",
    "rust-lld",
    "mold",
    "ar",
    "as",
    "cmake",
    "make",
    "gmake",
    "ninja",
    "nasm",
    "protoc",
    "wasm-ld",
];

/// Whether this is the Nexus Desktop binary (`nexus-desktop-gpui`, its dev and channel builds).
fn is_nexus_binary(facts: &Facts) -> bool {
    facts.program.starts_with("nexus-desktop") || facts.comm.starts_with("nexus-desktop")
}

/// The arguments that make the Nexus binary something other than the app (`main.rs` stops on each).
fn nexus_role(facts: &Facts) -> Option<Role> {
    let mut role = None;
    for arg in &facts.args {
        // `--nexus-web-host` is `web::protocol::HOST_ARG`: the process that hosts CEF for the app.
        if arg.starts_with("--type=") || arg == "--nexus-web-host" {
            return Some(Role::Web);
        }
        if arg == "--mcp" || arg == "--browser-mcp" || arg.starts_with("--mcp-launch") {
            return Some(Role::NexusMcp);
        }
        if role.is_none() {
            role = match arg.as_str() {
                "service" => Some(Role::Service),
                // `resources` is this report itself; `--process-recording` and `--frames` are a recording's work.
                "resources" | "--process-recording" | "--frames" => Some(Role::NexusMcp),
                _ => None,
            };
        }
    }
    role
}

fn base_name(text: &str) -> &str {
    text.rsplit(['/', '\\']).next().unwrap_or(text)
}

fn is_harness(facts: &Facts) -> bool {
    if HARNESSES.contains(&facts.program.as_str()) || HARNESSES.contains(&facts.comm.as_str()) {
        return true;
    }
    // A harness that runs on node or bun: the script's path names it (`.../@openai/codex/bin/codex.js`,
    // `.../claude-code/cli.js`).
    let interpreter = matches!(facts.program.as_str(), "node" | "bun" | "deno") || facts.comm == "node";
    interpreter
        && facts.args.first().is_some_and(|script| {
            let file = base_name(script).trim_end_matches(".js").trim_end_matches(".mjs");
            script.contains("claude-code") || HARNESSES.contains(&file)
        })
}

fn is_build_tool(facts: &Facts) -> bool {
    let named = |name: &str| {
        BUILD_TOOLS.contains(&name) || name.starts_with("build-script") || name.starts_with("build_script")
    };
    named(&facts.program) || named(&facts.comm)
}

/// The app's pid among `facts`: the Nexus binary with no subprocess arguments, the oldest when there are several.
/// `this` is the caller's own pid, which is the Nexus binary too when the report runs.
pub fn find_app(facts: &[Facts], this: u32) -> Option<u32> {
    facts
        .iter()
        .filter(|facts| facts.pid != this && is_nexus_binary(facts) && nexus_role(facts).is_none())
        .map(|facts| facts.pid)
        .min()
}

/// The role and session of every process in `facts`. `app` is the desktop app's pid, if it runs.
///
/// A process gets a session from its own environment, or else from its nearest ancestor that has one. Work under
/// the app or the service with no session (a terminal's command, say) is a tool or a build without a session.
pub fn classify(facts: &[Facts], app: Option<u32>) -> HashMap<u32, (Role, Option<String>)> {
    let by_pid: HashMap<u32, &Facts> = facts.iter().map(|facts| (facts.pid, facts)).collect();
    let ancestors = |pid: u32| {
        let mut chain = Vec::new();
        let mut at = by_pid.get(&pid).map(|facts| facts.ppid);
        while let Some(parent) = at {
            if parent == 0 || chain.len() > 64 || chain.contains(&parent) {
                break;
            }
            chain.push(parent);
            at = by_pid.get(&parent).map(|facts| facts.ppid);
        }
        chain
    };
    let is_root = |pid: u32| {
        Some(pid) == app
            || by_pid
                .get(&pid)
                .is_some_and(|facts| is_nexus_binary(facts) && nexus_role(facts) == Some(Role::Service))
    };

    let mut roles = HashMap::with_capacity(facts.len());
    for process in facts {
        let chain = ancestors(process.pid);
        let session = process.session.clone().or_else(|| {
            chain
                .iter()
                .find_map(|pid| by_pid.get(pid).and_then(|facts| facts.session.clone()))
        });
        let role = if Some(process.pid) == app {
            Role::App
        } else if is_nexus_binary(process) {
            nexus_role(process).unwrap_or(Role::App)
        } else if is_harness(process) && (session.is_some() || chain.first().is_some_and(|pid| is_root(*pid))) {
            Role::Harness
        } else if session.is_some() || chain.iter().any(|pid| is_root(*pid)) {
            if is_build_tool(process) {
                Role::Build
            } else {
                Role::Tool
            }
        } else {
            Role::Other
        };
        let session = if role == Role::Other { None } else { session };
        roles.insert(process.pid, (role, session));
    }
    roles
}

#[cfg(test)]
#[path = "classify_tests.rs"]
mod tests;
