use std::{fs, path::Path};

use nexus_workbench::process::{self, Spawn};

use super::{SANDBOX_EXEC, SessionAgent, wrap};

const FIXTURE_HOME: &str = "NEXUS_TEST_SEATBELT_HOME";
const TEST_NAME: &str = "agent_sandbox::seatbelt_tests::seatbelt_closes_the_acp_registry";

#[test]
fn seatbelt_closes_the_acp_registry() {
    if let Some(home) = std::env::var_os(FIXTURE_HOME) {
        assert_registry_is_closed(Path::new(&home));
        return;
    }

    // The switch is cached for the process lifetime. Enable it in a separate test process.
    let home = tempfile::tempdir().expect("isolated home");
    let output = process::command(std::env::current_exe().expect("test binary"))
        .args(["--exact", TEST_NAME, "--nocapture"])
        .env(FIXTURE_HOME, home.path())
        .env("HOME", home.path())
        .env(nexus_desktop_core::agent_sandbox::FLAG, "1")
        .output()
        .expect("run the Seatbelt test with the sandbox enabled");
    assert!(
        output.status.success() && home.path().join("work/result").is_file(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn assert_registry_is_closed(home: &Path) {
    let work = home.join("work");
    fs::create_dir(&work).expect("create working directory");
    fs::write(work.join("input"), "working directory\n").expect("write working file");
    let registry = crate::paths::local_acp_dir(home);
    fs::create_dir_all(&registry).expect("create registry folder");
    let database = registry.join("profiles.sqlite3");
    fs::write(&database, "approval\n").expect("write registry fixture");

    let script = r#"
        set -eu
        [ "$#" -eq 1 ] || exit 4
        registry=$1
        if /bin/cat "$registry/profiles.sqlite3"; then exit 1; fi
        if (printf 'changed\n' >> "$registry/profiles.sqlite3"); then exit 2; fi
        if (printf 'new\n' > "$registry/new"); then exit 3; fi
        /bin/cat input > result
    "#;
    let spawn = Spawn {
        program: "/bin/sh".into(),
        args: [
            "-c",
            script,
            "registry-test",
            registry.to_str().expect("UTF-8 test path"),
        ]
        .map(String::from)
        .to_vec(),
        env: Default::default(),
        cwd: work.clone(),
    };
    for agent in [SessionAgent::Antigravity, SessionAgent::Acp] {
        let wrapped = wrap(&spawn, agent, "registry-test")
            .expect("prepare the shared sandbox")
            .expect("sandbox must be available");
        assert_eq!(wrapped.program, Path::new(SANDBOX_EXEC));
        let output = process::command(&wrapped.program)
            .args(&wrapped.args)
            .current_dir(&wrapped.cwd)
            .output()
            .expect("start sandboxed child");
        assert!(
            output.status.success(),
            "{agent:?}: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(fs::read_to_string(work.join("result")).unwrap(), "working directory\n");
        assert_eq!(fs::read_to_string(&database).unwrap(), "approval\n");
        assert!(!registry.join("new").exists());
    }
}
