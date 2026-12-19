use std::path::{Path, PathBuf};

use super::*;

/// A folder with a closed part, an open folder inside it, and a file outside.
struct Tree {
    root: PathBuf,
}

impl Tree {
    fn new(name: &str) -> Tree {
        let root = std::env::temp_dir().join(format!("nexus-agent-sandbox-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("closed").join("open")).expect("folders");
        std::fs::create_dir_all(root.join("elsewhere")).expect("folders");
        std::fs::write(root.join("closed").join("secret.txt"), "closed words").expect("file");
        std::fs::write(root.join("closed").join("open").join("page.txt"), "open words").expect("file");
        std::fs::write(root.join("elsewhere").join("plain.txt"), "plain words").expect("file");
        Tree { root }
    }

    fn plan(&self) -> Plan {
        Plan {
            closed: vec![self.root.join("closed")],
            open: vec![self.root.join("closed").join("open")],
            ..Plan::default()
        }
    }

    fn secret(&self) -> PathBuf {
        self.root.join("closed").join("secret.txt")
    }

    fn page(&self) -> PathBuf {
        self.root.join("closed").join("open").join("page.txt")
    }

    fn plain(&self) -> PathBuf {
        self.root.join("elsewhere").join("plain.txt")
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn nexus_s_own_agent_and_a_switch_left_off_start_as_before() {
    let spawn = Spawn {
        program: "agent".into(),
        args: vec!["--flag".into()],
        env: Default::default(),
        cwd: std::env::temp_dir(),
    };
    // The switch is off in tests, and Nexus's own agent is never wrapped.
    assert!(wrap(&spawn, SessionAgent::Claude, "session").expect("wrap").is_none());
    assert!(wrap(&spawn, SessionAgent::Nexus, "session").expect("wrap").is_none());
}

#[cfg(unix)]
#[test]
fn desktop_service_secrets_follow_the_locked_store_and_only_migrate_the_default_cache() {
    use nexus_workbench::secret_files;

    // Each service process selects its store once. Give each case its own home and launch hook.
    const STORE: &str = "NEXUS_TEST_SECRET_STORE";
    const NAME: &str =
        "agent_sandbox::tests::desktop_service_secrets_follow_the_locked_store_and_only_migrate_the_default_cache";
    let Ok(case) = std::env::var(STORE) else {
        for case in ["default", "custom"] {
            let temp = tempfile::tempdir().expect("isolated home");
            let done = nexus_workbench::process::command(std::env::current_exe().expect("test binary"))
                .args(["--exact", NAME])
                .env(STORE, case)
                .env("HOME", temp.path())
                .status()
                .expect("run service fixture");
            assert!(done.success(), "{case} store");
            assert!(temp.path().join("checked").exists(), "service fixture ran");
        }
        return;
    };
    let home = home().expect("fixture home");
    assert!(home.starts_with(std::env::temp_dir()));
    let default = crate::paths::data_dir().expect("default store");
    let data = if case == "default" {
        default.clone()
    } else {
        home.join("custom")
    };
    let old = secret_files::write(&crate::paths::cache_dir().join(FOLDER), "session", "legacy").expect("old cache");
    let root = policy::secrets_base(&home);
    let expected = secret_files::store_base(&root, &data);
    let selected = service_secrets(&data);
    assert_eq!(selected, expected);
    assert_eq!(store_secrets(&root), selected);
    assert_eq!(old.is_file(), data != default);
    let file = secret_files::write(&selected, "session", "fixture").expect("service file");
    assert_eq!(
        file.parent(),
        Some(secret_files::session_dir(&expected, "session").as_path())
    );
    std::fs::write(home.join("checked"), []).expect("fixture completed");
}

#[cfg(unix)]
#[test]
fn the_old_secrets_folder_goes_only_when_no_folder_on_its_way_is_a_link() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().expect("temp dir");
    let old_secrets = |root: &Path| root.join("nexus-desktop-gpui").join("secret-files");
    let fill = |dir: &Path| {
        std::fs::create_dir_all(dir.join("session")).expect("folders");
        std::fs::write(dir.join("session").join("value"), "words").expect("file");
    };

    let plain = temp.path().join("plain");
    fill(&old_secrets(&plain));
    remove_unless_linked(&plain, &old_secrets(&plain));
    assert!(!old_secrets(&plain).exists());
    assert!(
        plain.join("nexus-desktop-gpui").is_dir(),
        "only the secrets folder goes"
    );

    // The app's cache folder, or the cache root itself, is a link to a folder with its own `secret-files`.
    let elsewhere = temp.path().join("elsewhere");
    fill(&old_secrets(&elsewhere));
    let linked_app = temp.path().join("linked-app");
    std::fs::create_dir(&linked_app).expect("cache root");
    symlink(
        elsewhere.join("nexus-desktop-gpui"),
        linked_app.join("nexus-desktop-gpui"),
    )
    .expect("app link");
    remove_unless_linked(&linked_app, &old_secrets(&linked_app));
    let linked_root = temp.path().join("linked-root");
    symlink(&elsewhere, &linked_root).expect("root link");
    remove_unless_linked(&linked_root, &old_secrets(&linked_root));
    assert!(old_secrets(&elsewhere).join("session").join("value").is_file());
}

#[cfg(unix)]
fn command(spawn: &Spawn) -> std::process::Command {
    let mut command = nexus_workbench::process::command(&spawn.program);
    command.args(&spawn.args);
    command
}

/// Runs `spawn` and returns whether it succeeded and what it printed.
#[cfg(unix)]
fn run(spawn: &Spawn) -> (bool, String) {
    let output = command(spawn).output().expect("the sandbox starts");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    )
}

#[cfg(unix)]
fn cat(path: &Path) -> Spawn {
    Spawn {
        program: "/bin/cat".into(),
        args: vec![path.to_string_lossy().into_owned()],
        env: Default::default(),
        cwd: std::env::temp_dir(),
    }
}

/// Whether this system can sandbox here: always on macOS, with a working `bwrap` on Linux.
#[cfg(unix)]
fn can_sandbox() -> bool {
    #[cfg(target_os = "linux")]
    if tool().is_none() {
        eprintln!("no working bwrap here: the Linux sandbox test is skipped");
        return false;
    }
    true
}

/// Whether bwrap gives the sandbox its own processes here: in some containers it cannot.
#[cfg(target_os = "linux")]
fn own_processes() -> bool {
    if !can_sandbox() {
        return false;
    }
    if tool().is_some_and(|(_, processes)| processes == policy::Processes::Shared) {
        eprintln!("bwrap could not make its own process namespace and /proc here: the test is skipped");
        return false;
    }
    true
}

#[cfg(unix)]
#[test]
fn a_sandboxed_command_cannot_read_a_closed_folder() {
    if !can_sandbox() {
        return;
    }
    let tree = Tree::new("read");
    let plan = tree.plan();
    let (read, _) = run(&sandboxed(cat(&tree.secret()), &plan));
    assert!(!read, "the closed file was read");
    let (read, text) = run(&sandboxed(cat(&tree.page()), &plan));
    assert!(read && text == "open words", "the open folder stays readable");
    let (read, text) = run(&sandboxed(cat(&tree.plain()), &plan));
    assert!(read && text == "plain words", "the rest stays readable");
    // A file written in the open folder from inside lands on disk.
    let written = tree.root.join("closed").join("open").join("written.txt");
    let write = Spawn {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), format!("echo hi > '{}'", written.display())],
        env: Default::default(),
        cwd: std::env::temp_dir(),
    };
    assert!(run(&sandboxed(write, &plan)).0);
    assert_eq!(std::fs::read_to_string(&written).expect("written").trim(), "hi");
}

#[cfg(target_os = "linux")]
#[test]
fn a_sandboxed_command_gets_its_own_pid_namespace_and_proc() {
    if !own_processes() {
        return;
    }
    let tree = Tree::new("pid");
    let host_namespace = std::fs::read_link("/proc/self/ns/pid").expect("host PID namespace");
    let inspect = Spawn {
        program: "/bin/sh".into(),
        args: vec![
            "-c".into(),
            // The PID reported by procfs must match the PID the kernel gives the shell.
            r#"read -r pid rest < /proc/self/stat && test "$pid" = "$$" && readlink /proc/self/ns/pid"#.into(),
        ],
        env: Default::default(),
        cwd: std::env::temp_dir(),
    };
    let (read, namespace) = run(&sandboxed(inspect, &tree.plan()));
    assert!(read, "the sandbox's /proc must use its local PIDs");
    assert_ne!(
        Path::new(namespace.trim()),
        host_namespace,
        "PID namespaces must differ"
    );
}

/// Runs `bwrap <inner_args> -- /bin/echo nested` inside the sandbox of a fresh tree `name`, and checks that it
/// started.
#[cfg(target_os = "linux")]
fn assert_nested_starts(name: &str, inner_args: &[&str]) {
    let tree = Tree::new(name);
    let plan = tree.plan();
    let mut args: Vec<String> = inner_args.iter().map(|arg| arg.to_string()).collect();
    args.extend(["--", "/bin/echo", "nested"].map(String::from));
    let spawn = Spawn {
        program: "bwrap".into(),
        args,
        env: Default::default(),
        cwd: std::env::temp_dir(),
    };
    let (started, text) = run(&sandboxed(spawn, &plan));
    assert!(started && text.trim() == "nested", "{inner_args:?}: {text}");
}

#[cfg(unix)]
#[test]
fn a_running_sandbox_reads_only_its_own_secret_files_through_cleanup() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;

    use nexus_workbench::secret_files;

    if !can_sandbox() {
        return;
    }
    let tree = Tree::new("secret-files");
    let root = policy::secrets_base(&tree.root);
    let data = crate::paths::data_dir().expect("app store");
    let base = secret_files::store_base(&root, &data);
    let sibling = secret_files::store_base(&root, &tree.root.join("second-store"));
    let same_session = secret_files::write(&sibling, "own", "other store").expect("other store file");
    let grants = secret_files::Grants::default();
    let first = grants
        .issue(
            &base,
            &nexus_workbench::app_socket::Grant {
                thread: "own".into(),
                run: "run".into(),
                scope: "org".into(),
                sign_in: "me".into(),
            },
            "key",
            "first\n",
            false,
        )
        .expect("first file")
        .path;
    let other = secret_files::write(&base, "other", "other\n").expect("other file");
    let own = secret_files::session_dir(&base, "own");

    // One sandbox runs the whole time, as an agent does: it runs each line it gets as a shell command, then prints
    // `=ok` or `=no`.
    let agent = Spawn {
        program: "/bin/sh".into(),
        args: vec![
            "-c".into(),
            "while IFS= read -r line; do if /bin/sh -c \"$line\" 2>/dev/null; then echo =ok; else echo =no; fi; done"
                .into(),
        ],
        env: Default::default(),
        cwd: tree.root.clone(),
    };
    let wrapped = wrap_with(&agent, SessionAgent::Antigravity, "own", &tree.root)
        .expect("prepare sandbox")
        .expect("sandbox available");
    let mut agent = command(&wrapped)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("sandboxed agent");
    let mut input = agent.stdin.take().expect("agent stdin");
    let mut output = BufReader::new(agent.stdout.take().expect("agent stdout"));
    let mut ask = |line: String| {
        writeln!(input, "{line}").expect("send a command");
        let mut printed = String::new();
        loop {
            let mut next = String::new();
            assert!(
                output.read_line(&mut next).expect("agent output") > 0,
                "the agent ended"
            );
            match next.as_str() {
                "=ok\n" => return (true, printed),
                "=no\n" => return (false, printed),
                _ => printed.push_str(&next),
            }
        }
    };
    let quoted = |path: &Path| format!("'{}'", path.display());
    let cat = |path: &Path| format!("/bin/cat {}", quoted(path));
    assert!(!ask(cat(&other)).0, "the other session's file was read");
    assert!(!ask(cat(&same_session)).0, "same session in a different store");
    // Moving the closed folder or the open one aside from inside fails: the app's next files land where they were.
    if cfg!(target_os = "linux") {
        for (from, to) in [(&root, tree.root.join("moved")), (&own, base.join("moved"))] {
            assert!(
                !ask(format!("/bin/mv {} {}", quoted(from), quoted(&to))).0,
                "{} was moved",
                from.display()
            );
            assert!(from.is_dir() && !to.exists());
        }
    }
    // A file the app writes for another session while this agent runs stays closed to it.
    let other_late = secret_files::write(&base, "other", "other late\n").expect("other file after launch");
    assert!(!ask(cat(&other_late)).0, "the other session's new file was read");
    let mut read = |path: &Path, expected: &str| assert_eq!(ask(cat(path)), (true, expected.to_string()));
    read(&first, "first\n");
    let late = secret_files::write(&base, "own", "late\n").expect("file after launch");
    read(&late, "late\n");
    secret_files::remove(&late);
    grants.end_run("run");
    assert!(!first.exists());
    let next = secret_files::write(&base, "own", "next\n").expect("file after removal");
    read(&next, "next\n");
    secret_files::clear_files(&base);
    assert!(!next.exists());
    assert!(same_session.is_file());
    let final_file = secret_files::write(&base, "own", "last\n").expect("file after startup cleanup");
    read(&final_file, "last\n");
    assert!(!ask(cat(&other)).0, "the other session's file was read");
    drop(input);
    assert!(agent.wait().expect("the agent exits").success());
}

/// Codex and Claude Code start sandboxes of their own (bubblewrap or Landlock on Linux): one must still start inside
/// this one. macOS cannot start a Seatbelt sandbox inside another, so Codex is left out there
/// (`nexus_desktop_core::agent_sandbox::left_out`).
#[cfg(target_os = "linux")]
#[test]
fn a_sandbox_starts_inside_the_sandbox() {
    if !can_sandbox() {
        return;
    }
    assert_nested_starts("nested", &["--dev-bind", "/", "/"]);
}

/// Claude Code's and Codex's Linux sandboxes make a process namespace and procfs of their own inside this one.
#[cfg(target_os = "linux")]
#[test]
fn a_sandbox_with_its_own_processes_starts_inside_the_sandbox() {
    if !own_processes() {
        return;
    }
    assert_nested_starts(
        "nested-pid",
        &["--dev-bind", "/", "/", "--unshare-pid", "--proc", "/proc"],
    );
}

#[cfg(windows)]
#[test]
fn a_restricted_command_cannot_read_a_closed_folder() {
    let tree = Tree::new("restricted");
    let plan = tree.plan();
    close_folders(&plan);
    close_folders(&plan);
    let listing = nexus_workbench::process::command("icacls")
        .arg(tree.root.join("closed"))
        .output()
        .expect("icacls");
    let listing = String::from_utf8_lossy(&listing.stdout);
    let denies = listing
        .lines()
        .filter(|line| line.trim_end().ends_with(":(OI)(CI)(DENY)(R)"));
    assert_eq!(denies.count(), 1, "a second launch adds no second entry: {listing}");
    let comspec = std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".into());
    let restricted = |path: &Path| {
        let line = policy::windows_command_line(&[
            comspec.clone(),
            "/c".into(),
            "type".into(),
            path.to_string_lossy().into_owned(),
        ]);
        nexus_process_tree::restricted::run_restricted(line.as_ref()).expect("started")
    };
    assert_ne!(restricted(&tree.secret()), 0, "the closed file was read");
    assert_eq!(restricted(&tree.page()), 0, "the open folder stays readable");
    assert_eq!(restricted(&tree.plain()), 0, "the rest stays readable");
    // The person's own processes still read it.
    assert_eq!(std::fs::read_to_string(tree.secret()).expect("read"), "closed words");
}

#[cfg(unix)]
#[test]
fn the_plan_excludes_local_service_credentials() {
    let plan = plan(Path::new("/home/test-user"), None);
    let data = crate::paths::data_dir().expect("test data directory");
    assert!(plan.files.contains(&data.join("token")));
    assert!(plan.files.contains(&data.join("outside-access.json")));
    let id = nexus_desktop_core::settings::APP_IDENTIFIER;
    assert!(
        plan.files
            .contains(&nexus_desktop_core::service::socket_here(id, &data))
    );
    assert!(plan.files.contains(&data.join("run/service.sock")));
    assert!(!plan.files.iter().any(|path| path.ends_with("sessions.sock")));
}

#[cfg(target_os = "linux")]
#[test]
fn a_linux_sandbox_drops_dbus_addresses_and_activation_variables() {
    let bus_env = [
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/fixture/bus"),
        ("DBUS_STARTER_ADDRESS", "unix:path=/fixture/starter"),
        ("DBUS_STARTER_BUS_TYPE", "session"),
    ];
    let spawn = Spawn {
        program: "/bin/true".into(),
        args: Vec::new(),
        env: bus_env
            .into_iter()
            .map(|(key, value)| (key.into(), value.into()))
            .collect(),
        cwd: std::env::temp_dir(),
    };
    let wrapped = sandboxed_with(
        spawn,
        &Plan::default(),
        (Path::new("/usr/bin/bwrap"), policy::Processes::Own),
    );
    for (key, _) in bus_env {
        assert!(!wrapped.env.contains_key(key));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn the_bus_address_list_closes_each_filesystem_socket() {
    use std::os::unix::net::UnixListener;

    let temp = tempfile::tempdir().expect("test runtime");
    let first = temp.path().join("one,1");
    let second = temp.path().join("two");
    let _first = UnixListener::bind(&first).expect("test listener");
    let _second = UnixListener::bind(&second).expect("test listener");
    let mut plan = Plan::default();
    let addresses = format!(
        "unix:path={}/one%2C1,guid=0123456789abcdef0123456789abcdef;unix:path={}",
        temp.path().display(),
        second.display(),
    );
    assert!(!add_session_bus_paths(&mut plan, &addresses));
    assert_eq!(plan.files, [first.clone(), second.clone()]);
    for non_path in [
        "unix:abstract=/tmp/bus",
        "unix:tmpdir=/tmp",
        "tcp:host=localhost,port=5555",
    ] {
        assert!(add_session_bus_paths(&mut plan, &format!("{addresses};{non_path}")));
    }
    assert_eq!(plan.files, [first, second]);
}

#[cfg(target_os = "linux")]
#[test]
fn a_linux_sandbox_blocks_the_runtime_bus_and_systemd_sockets() {
    use std::os::unix::net::{UnixListener, UnixStream};

    // Run this test again inside the sandbox to connect without any extra test tools.
    const RUNTIME: &str = "NEXUS_TEST_SANDBOX_RUNTIME";
    const NAME: &str = "agent_sandbox::tests::a_linux_sandbox_blocks_the_runtime_bus_and_systemd_sockets";
    const CHECKED: &str = "checked runtime sockets";
    let closed = ["bus", "systemd/private"];
    let open = "other.sock";
    if let Some(runtime) = std::env::var_os(RUNTIME) {
        let runtime = PathBuf::from(runtime);
        for socket in closed {
            assert!(
                UnixStream::connect(runtime.join(socket)).is_err(),
                "{socket} was reachable"
            );
        }
        UnixStream::connect(runtime.join(open)).expect("other runtime sockets stay reachable");
        println!("{CHECKED}");
        return;
    }

    if !can_sandbox() {
        return;
    }

    let temp = tempfile::tempdir().expect("test runtime parent");
    let runtime = temp.path().join("runtime");
    std::fs::create_dir_all(runtime.join("systemd")).expect("systemd folder");
    let _listeners = [closed[0], closed[1], open].map(|socket| {
        let path = runtime.join(socket);
        let listener = UnixListener::bind(&path).expect("test listener");
        UnixStream::connect(&path).expect("socket is reachable before sandboxing");
        listener
    });
    let vars = |name: &str| (name == "XDG_RUNTIME_DIR").then(|| runtime.display().to_string());
    let plan = policy::plan(Os::Linux, temp.path(), &vars, None, false, None, None);
    let spawn = Spawn {
        program: std::env::current_exe().expect("test binary"),
        args: ["--exact", NAME, "--nocapture"].map(String::from).to_vec(),
        env: [(RUNTIME.into(), runtime.display().to_string())].into(),
        cwd: temp.path().to_path_buf(),
    };
    let wrapped = sandboxed(spawn, &plan);
    let output = command(&wrapped)
        .env_clear()
        .envs(&wrapped.env)
        .current_dir(&wrapped.cwd)
        .output()
        .expect("run the socket test inside bubblewrap");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && stdout.contains(CHECKED),
        "{stdout}\n{stderr}"
    );
}
