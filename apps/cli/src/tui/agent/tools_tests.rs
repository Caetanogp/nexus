use super::*;

fn workspace() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nexus-agent-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("src")).expect("workspace");
    std::fs::write(dir.join("src/main.rs"), "fn main() {\n    println!(\"hi\");\n}\n").expect("file");
    dir
}

fn allow(_: Ask) -> Decision {
    Decision::Allow
}

#[test]
fn paths_stay_inside_the_workspace() {
    let root = Path::new("/work/repo");
    assert_eq!(
        inside(root, "src/../Cargo.toml"),
        Ok(PathBuf::from("/work/repo/Cargo.toml"))
    );
    assert!(inside(root, "../other/secret").is_err());
    assert!(inside(root, "/etc/passwd").is_err());
    assert_eq!(inside(root, "/work/repo/a.rs"), Ok(PathBuf::from("/work/repo/a.rs")));
}

#[cfg(unix)]
#[test]
fn a_symlink_out_of_the_workspace_is_outside() {
    let dir = workspace();
    let elsewhere = std::env::temp_dir().join(format!("nexus-elsewhere-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&elsewhere).expect("folder");
    std::fs::write(elsewhere.join("secret.txt"), "x").expect("file");
    std::os::unix::fs::symlink(&elsewhere, dir.join("link")).expect("symlink");
    assert!(inside(&dir, "link/secret.txt").is_err());
    assert!(inside(&dir, "link/new.txt").is_err(), "a new file behind the link too");
    assert!(inside(&dir, "src/new.rs").is_ok());
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(elsewhere);
}

#[test]
fn reads_lists_and_edits() {
    let dir = workspace();
    let (text, action) = run(
        "read_file",
        r#"{"path":"src/main.rs","offset":2,"limit":1}"#,
        &dir,
        &mut allow,
    );
    assert!(text.starts_with("    2      println!"), "{text}");
    assert!(text.ends_with("(1 of 3 lines shown; read on with offset.)"));
    assert_eq!(
        action,
        Action::Read {
            path: "src/main.rs".into(),
            lines: 1
        }
    );
    let (text, _) = run("list_dir", "{}", &dir, &mut allow);
    assert_eq!(text, "src/");

    let args = r#"{"path":"src/main.rs","old_string":"\"hi\"","new_string":"\"hello\""}"#;
    let mut asked = Vec::new();
    let (text, action) = run("edit_file", args, &dir, &mut |ask| {
        asked.push(ask);
        Decision::Allow
    });
    assert_eq!(text, "Edited src/main.rs: +1 -1 lines.");
    assert!(matches!(
        action,
        Action::Edited {
            added: 1,
            removed: 1,
            created: false,
            ..
        }
    ));
    assert!(
        matches!(&asked[0], Ask::Edit { diff, .. } if diff.iter().any(|line| line.contains("+    println!(\"hello\");")))
    );
    assert!(
        std::fs::read_to_string(dir.join("src/main.rs"))
            .unwrap_or_default()
            .contains("hello")
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_declined_change_is_not_made() {
    let dir = workspace();
    let (text, action) = run("write_file", r#"{"path":"notes.md","content":"x"}"#, &dir, &mut |_| {
        Decision::Deny
    });
    assert!(text.starts_with("Declined:"));
    assert!(matches!(action, Action::Failed { .. }));
    assert!(!dir.join("notes.md").exists());
    let (text, _) = run(
        "edit_file",
        r#"{"path":"src/main.rs","old_string":"nope","new_string":"x"}"#,
        &dir,
        &mut allow,
    );
    assert_eq!(text, "Error: old_string does not occur in src/main.rs");
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn runs_a_command_and_stops_a_slow_one() {
    let dir = workspace();
    let (text, action) = run(
        "run_command",
        r#"{"command":"echo out; echo err >&2; exit 3"}"#,
        &dir,
        &mut allow,
    );
    assert_eq!(text, "Exit code 3.\nout\nerr\n");
    assert!(matches!(action, Action::Ran { exit: Some(3), .. }));
    let (text, _) = run(
        "run_command",
        r#"{"command":"sleep 5","timeout_seconds":1}"#,
        &dir,
        &mut allow,
    );
    assert!(text.starts_with("Stopped after 1 seconds."), "{text}");
    let _ = std::fs::remove_dir_all(dir);
}

/// `nexus` in a command is the CLI that runs the agent: a link to it, alone in a folder that is first on the `PATH`.
#[cfg(unix)]
#[test]
fn a_folder_with_only_a_link_to_this_cli_goes_first_on_the_path() {
    use std::os::unix::fs::PermissionsExt;
    let dir = workspace();
    // A stand-in for the CLI: a program that says it ran.
    let program = dir.join("the-cli");
    std::fs::write(&program, "#!/bin/sh\necho linked \"$@\"\n").expect("the program");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("its mode");
    let program = program.as_path();
    let linked = cli_link(&dir, program).expect("the link");
    assert!(linked.starts_with(dir.join("agent-bin")));
    let entries: Vec<_> = std::fs::read_dir(&linked)
        .expect("the folder")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name())
        .collect();
    assert_eq!(
        entries,
        ["nexus"],
        "nothing else: no other program changes its place on the PATH"
    );
    assert_eq!(std::fs::read_link(linked.join("nexus")).ok().as_deref(), Some(program));
    assert_eq!(cli_link(&dir, program).as_ref(), Some(&linked), "made once");
    assert_ne!(
        cli_link(&dir, Path::new("/bin/ls")).as_ref(),
        Some(&linked),
        "another build has a folder of its own"
    );
    let path = path_with(&linked).expect("a PATH");
    assert_eq!(std::env::split_paths(&path).next().as_ref(), Some(&linked));
    // With the folder first on its `PATH`, a command's `nexus` is that program.
    let command = format!("export PATH=\"{}:$PATH\"; nexus pages list", linked.display());
    let (exit, output) = run_command(&dir, &command, COMMAND_TIMEOUT).expect("the command ran");
    assert_eq!((exit, output.trim()), (Some(0), "linked pages list"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_saved_conversations_tools_show_as_they_ran() {
    let edit = replay(
        "edit_file",
        r#"{"path":"a.py","old_string":"hi","new_string":"hello"}"#,
        "Edited a.py: +1 -1 lines.",
    );
    assert!(
        matches!(&edit, Action::Edited { path, added: 1, removed: 1, created: false, diff } if path == "a.py" && diff.iter().any(|line| line == "+hello")),
        "{edit:?}"
    );
    assert_eq!(
        replay("run_command", r#"{"command":"ls"}"#, "Exit code 0.\na.py\nb.py"),
        Action::Ran {
            command: "ls".into(),
            exit: Some(0),
            output: "a.py\nb.py".into()
        }
    );
    assert_eq!(
        replay("read_file", r#"{"path":"a.py"}"#, "1  hi\n2  there"),
        Action::Read {
            path: "a.py".into(),
            lines: 2
        }
    );
    assert!(matches!(
        replay("run_command", r#"{"command":"rm -rf x"}"#, "Declined: the person declined it."),
        Action::Failed { error, .. } if error == "declined"
    ));
    assert!(matches!(
        replay("mcp__nexus_app__list_sessions", "{}", "Error: off"),
        Action::Called { error: true, output, .. } if output == "off"
    ));
    assert_eq!(
        replay("nexus_docs", r#"{"topic":"billing"}"#, "# Budgets"),
        Action::Docs {
            topic: "spend".into(),
            text: "# Budgets".into()
        }
    );
}
