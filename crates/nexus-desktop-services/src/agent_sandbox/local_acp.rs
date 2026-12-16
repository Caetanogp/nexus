//! Select a sandbox for Acp even though it has no built-in coding identity.

#[cfg(target_os = "linux")]
use nexus_workbench::local_acp::CwdIdentity;
use nexus_workbench::{local_acp::UNAVAILABLE, process::Spawn};

#[cfg(target_os = "linux")]
pub fn protect_grant(spawn: &Spawn, cwd: CwdIdentity) -> Result<Spawn, String> {
    linux(spawn, Some(cwd))
}

#[cfg(target_os = "linux")]
fn verify_cwd(spawn: &Spawn, cwd: CwdIdentity) -> Result<Spawn, String> {
    if !spawn.program.is_absolute() {
        return Err(UNAVAILABLE.into());
    }
    // Bubblewrap may resolve cwd again after mounting. Check the inherited directory inside
    // the namespace, then exec without changing directory. Only the agent gets its environment.
    let mut args = vec![
        "-c".into(),
        r#"actual=$(/usr/bin/stat -L --format=%d:%i -- .) || exit 126
[ "$actual" = "$1" ] || exit 126
remaining=$2
shift 2
while [ "$remaining" -gt 0 ]; do
    export "$1" || exit 126
    shift
    remaining=$((remaining - 1))
done
exec "$@""#
            .into(),
        "nexus-local-acp".into(),
        format!("{}:{}", cwd.device, cwd.inode),
        spawn.env.len().to_string(),
    ];
    args.extend(spawn.env.iter().map(|(name, value)| format!("{name}={value}")));
    args.push(spawn.program.to_str().ok_or(UNAVAILABLE)?.to_owned());
    args.extend(spawn.args.iter().cloned());
    Ok(Spawn {
        program: "/bin/sh".into(),
        args,
        cwd: spawn.cwd.clone(),
        env: Default::default(),
    })
}

pub fn protect(spawn: &Spawn) -> Result<Spawn, String> {
    #[cfg(target_os = "linux")]
    return linux(spawn, None);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = spawn;
        Err(UNAVAILABLE.into())
    }
}

#[cfg(target_os = "linux")]
fn linux(spawn: &Spawn, cwd: Option<CwdIdentity>) -> Result<Spawn, String> {
    use std::path::{Path, PathBuf};

    let bwrap = Path::new("/usr/bin/bwrap");
    if !crate::local_acp::allowed_policy() || !bwrap.is_file() {
        return Err(UNAVAILABLE.into());
    }
    let env = |name: &str| std::env::var(name).ok();
    let child_home = spawn.env.get("HOME").map(PathBuf::from).ok_or(UNAVAILABLE)?;
    let desktop_home = super::home().ok_or(UNAVAILABLE)?;
    if !desktop_home.is_absolute()
        || desktop_home.canonicalize().ok() != Some(child_home.canonicalize().map_err(|_| UNAVAILABLE)?)
    {
        return Err(UNAVAILABLE.into());
    }

    // Avoid any unprotected Secret Service route. The private PID namespace also removes
    // access to the host's process descriptors and mounted file systems through /proc.
    let runtime = env("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/run/user"));
    if !runtime.starts_with("/run/user") || !Path::new("/run/user").is_dir() {
        return Err(UNAVAILABLE.into());
    }
    if let Some(address) = env("DBUS_SESSION_BUS_ADDRESS")
        && address != format!("unix:path={}/bus", runtime.display())
    {
        return Err(UNAVAILABLE.into());
    }
    super::ensure_folders(&desktop_home);
    let mut plan = super::policy::plan(super::Os::Linux, &desktop_home, &env, None, true, None);
    plan.open.clear();
    plan.closed
        .push(nexus_desktop_core::settings::config_dir().ok_or(UNAVAILABLE)?);
    plan.closed.push(crate::paths::data_dir().ok_or(UNAVAILABLE)?);
    plan.closed.push(crate::paths::own_data_dir().ok_or(UNAVAILABLE)?);
    let config = nexus_client::config::default_config_path(&env);
    if !config.is_absolute() {
        return Err(UNAVAILABLE.into());
    }
    plan.files.push(config);
    // Mask canonical locations too, including a redirected config file.
    for paths in [&mut plan.closed, &mut plan.files] {
        let canonical: Vec<_> = paths.iter().filter_map(|path| path.canonicalize().ok()).collect();
        paths.extend(canonical);
        paths.sort();
        paths.dedup();
    }
    if let Some(cwd) = cwd {
        sandboxed(&verify_cwd(spawn, cwd)?, bwrap, &plan)
    } else {
        sandboxed(spawn, bwrap, &plan)
    }
}

#[cfg(target_os = "linux")]
fn sandboxed(spawn: &Spawn, bwrap: &std::path::Path, plan: &super::Plan) -> Result<Spawn, String> {
    if plan
        .closed
        .iter()
        .chain(&plan.files)
        .any(|path| path.to_str().is_none())
    {
        return Err(UNAVAILABLE.into());
    }
    let mut args = super::policy::bwrap_args(plan, super::policy::Processes::Own, &|path| {
        path.exists() && !path.starts_with("/run/user")
    });
    args.extend(
        [
            "--unshare-user",
            "--disable-userns",
            "--unshare-ipc",
            "--tmpfs",
            "/run/user",
            "--",
        ]
        .map(String::from),
    );
    args.push(spawn.program.to_str().ok_or(UNAVAILABLE)?.to_owned());
    args.extend(spawn.args.iter().cloned());
    Ok(Spawn {
        program: bwrap.into(),
        args,
        ..spawn.clone()
    })
}

#[cfg(all(test, target_os = "linux"))]
#[test]
#[ignore = "requires bubblewrap and Linux user namespaces"]
fn local_acp_sandbox_closes_synthetic_desktop_and_cli_credentials() {
    use std::{path::Path, process::Stdio};

    let dir = tempfile::tempdir().expect("sandbox fixture");
    let closed = dir.path().join("desktop-config");
    let cli = dir.path().join("cli-config.json");
    let public = dir.path().join("project");
    std::fs::create_dir(&closed).expect("make a synthetic Desktop config directory");
    std::fs::write(closed.join("vault.json"), "fake-desktop-credential").expect("write a synthetic Desktop credential");
    std::fs::write(&cli, "fake-cli-credential").expect("write a synthetic CLI credential");
    std::fs::write(&public, "project fixture").expect("write a project fixture");

    let program = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nexus-workbench/tests/fixtures/acp/fresh");
    let spawn = Spawn {
        program: program.canonicalize().expect("locate the offline ACP peer"),
        args: Vec::new(),
        cwd: dir.path().into(),
        env: [
            ("PATH".into(), "/usr/bin:/bin".into()),
            (
                "ACP_PRIVATE_FILE".into(),
                closed
                    .join("vault.json")
                    .to_str()
                    .expect("UTF-8 Desktop credential path")
                    .into(),
            ),
            (
                "ACP_EMPTY_FILE".into(),
                cli.to_str().expect("UTF-8 CLI credential path").into(),
            ),
            (
                "ACP_PUBLIC_FILE".into(),
                public.to_str().expect("UTF-8 project fixture path").into(),
            ),
        ]
        .into(),
    };
    let plan = super::Plan {
        closed: vec![closed],
        files: vec![cli],
        open: vec![],
    };
    let wrapped = sandboxed(&spawn, Path::new("/usr/bin/bwrap"), &plan).expect("prepare the sandboxed fake peer");
    let output = nexus_workbench::process::command(&wrapped.program)
        .args(&wrapped.args)
        .env_clear()
        .envs(&wrapped.env)
        .current_dir(&wrapped.cwd)
        .stdin(Stdio::null())
        .output()
        .expect("run the fake peer under bubblewrap");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
}

#[cfg(all(test, target_os = "linux"))]
mod production_tests;
