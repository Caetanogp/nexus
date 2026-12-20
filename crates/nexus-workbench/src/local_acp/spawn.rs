use std::{path::Path, process::Stdio};

use super::{Start, memory_tools};
use crate::{Result, orchestra::Toolsets, process::Spawn};
use nix::unistd::{Uid, User};

#[cfg(target_os = "linux")]
const LANG: &str = "C.UTF-8";
#[cfg(target_os = "macos")]
const LANG: &str = "en_US.UTF-8";

pub(super) fn spawn_spec(start: &Start<'_>, cwd: &Path, thread_id: &str) -> Result<(Spawn, Toolsets)> {
    if !cwd.is_absolute() || cwd.to_str().is_none() {
        return Err("Choose an absolute UTF-8 project folder.".into());
    }
    let toolsets = memory_tools::reviewed_toolsets(&start.profile)?;
    let declaration = start.profile.declaration();
    let home = User::from_uid(Uid::effective())
        .map_err(|_| "Could not determine the agent's local home folder.")?
        .and_then(|user| user.dir.to_str().filter(|_| user.dir.is_absolute()).map(String::from))
        .ok_or("Could not determine the agent's local home folder.")?;
    let mut env = [
        ("HOME".into(), home),
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("TMPDIR".into(), "/tmp".into()),
        ("LANG".into(), LANG.into()),
    ]
    .into_iter()
    .collect::<std::collections::HashMap<String, String>>();
    for (name, value) in &declaration.environment {
        if !allowed_name(name) {
            return Err(format!("The local ACP environment cannot include {name}."));
        }
        env.insert(name.clone(), value.clone());
    }
    env.insert("NEXUS_SESSION_ID".into(), thread_id.into());
    Ok((
        Spawn {
            program: declaration.resolved.clone(),
            args: declaration.args.clone(),
            cwd: cwd.into(),
            env,
        },
        toolsets,
    ))
}

fn allowed_name(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    ![
        "KEY",
        "TOKEN",
        "CREDENTIAL",
        "SOCKET",
        "AUTH",
        "SECRET",
        "PASSWORD",
        "PROXY",
        "MCP",
        "API",
        "AGENT_PID",
        "RUNTIME_DIR",
        "TEMP",
        "TMPDIR",
        "LANG",
        "LC_",
        "DISPLAY",
        "BUS_ADDRESS",
    ]
    .iter()
    .any(|part| name.contains(part))
}

pub(super) fn spawn(spec: &Spawn, check_policy: fn() -> Result<()>) -> Result<tokio::process::Child> {
    let mut command = crate::process::prepare_exact(spec);
    command.stderr(Stdio::null());
    nexus_process_tree::close_inherited_on_exec(&mut command);
    crate::tied_spawn::spawn_protected(spec, command, move |spec, command| {
        check_policy()?;
        crate::process::start(spec, command).map_err(|error| format!("Could not start the local ACP agent: {error}"))
    })
    .ok_or("Could not start the local ACP agent: agent spawner unavailable")?
}
