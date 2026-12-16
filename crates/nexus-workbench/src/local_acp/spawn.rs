use std::{path::Path, process::Stdio};

use super::{Start, cwd::PinnedDirectory};
use crate::{Result, process::Spawn};
use nix::unistd::{Uid, User};

pub(super) fn spawn_spec(start: &Start<'_>, cwd: &Path) -> Result<Spawn> {
    if !cwd.is_absolute() || cwd.to_str().is_none() {
        return Err("Choose an absolute UTF-8 project folder.".into());
    }
    let declaration = start.profile.declaration();
    let home = User::from_uid(Uid::effective())
        .map_err(|_| "Could not determine the agent's local home folder.")?
        .and_then(|user| user.dir.to_str().filter(|_| user.dir.is_absolute()).map(String::from))
        .ok_or("Could not determine the agent's local home folder.")?;
    let mut env = [
        ("HOME".into(), home),
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("TMPDIR".into(), "/tmp".into()),
        ("LANG".into(), "C.UTF-8".into()),
    ]
    .into_iter()
    .collect::<std::collections::HashMap<String, String>>();
    for (name, value) in &declaration.environment {
        if !allowed_name(name) {
            return Err(format!("The local ACP environment cannot include {name}."));
        }
        env.insert(name.clone(), value.clone());
    }
    Ok(Spawn {
        program: declaration.resolved.clone(),
        args: declaration.args.clone(),
        cwd: cwd.into(),
        env,
    })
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

pub(super) fn spawn(spec: &Spawn, cwd: Option<&PinnedDirectory>) -> std::io::Result<tokio::process::Child> {
    let mut command = crate::process::prepare_exact(spec);
    if let Some(directory) = cwd {
        // The directory descriptor stays open until the child changes directory.
        // It closes at exec, before the sandbox or agent receives control.
        command.current_dir(directory.proc_path());
    }
    command.stderr(Stdio::null());
    nexus_process_tree::close_inherited_on_exec(&mut command);
    crate::tied_spawn::spawn_protected(spec, command)
}
