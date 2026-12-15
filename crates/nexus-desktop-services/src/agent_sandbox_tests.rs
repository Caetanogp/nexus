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
            files: Vec::new(),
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
    assert_eq!(wrap(&spawn, SessionAgent::Claude), None);
    assert_eq!(wrap(&spawn, SessionAgent::Nexus), None);
}

/// Runs `spawn` and returns whether it succeeded and what it printed.
#[cfg(unix)]
fn run(spawn: &Spawn) -> (bool, String) {
    let output = nexus_workbench::process::command(&spawn.program)
        .args(&spawn.args)
        .output()
        .expect("the sandbox starts");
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
    if bwrap().is_none() {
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
    if bwrap().is_some_and(|(_, processes)| processes == policy::Processes::Shared) {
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
