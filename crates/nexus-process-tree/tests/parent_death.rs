//! A child tied with `term_on_parent_death` ends when its parent is killed. The test runs its own binary as that
//! parent: run with `NEXUS_PROCESS_TREE_PARENT=<file>`, this test starts the tied child, writes its pid there and
//! waits to be killed.
#![cfg(target_os = "linux")]

use std::time::{Duration, Instant};

const PARENT: &str = "NEXUS_PROCESS_TREE_PARENT";

fn alive(pid: i32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        !stat
            .rsplit(')')
            .next()
            .is_some_and(|rest| rest.trim_start().starts_with('Z'))
    })
}

#[test]
fn a_tied_child_gets_sigterm_when_its_parent_is_killed() {
    if let Ok(file) = std::env::var(PARENT) {
        // A test stand-in, never shipped: it needs no console rule.
        #[allow(clippy::disallowed_methods)]
        let mut command = std::process::Command::new("sleep");
        command.arg("60");
        nexus_process_tree::term_on_parent_death(&mut command);
        let mut child = command.spawn().unwrap_or_else(|e| panic!("sleep: {e}"));
        std::fs::write(&file, child.id().to_string()).unwrap_or_else(|e| panic!("{e}"));
        // The test kills this process while it waits; the child then gets SIGTERM.
        let _ = child.wait();
        return;
    }
    let file = std::env::temp_dir().join(format!("nexus-process-tree-parent-{}", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let exe = std::env::current_exe().unwrap_or_else(|e| panic!("{e}"));
    #[allow(clippy::disallowed_methods)]
    let mut parent = std::process::Command::new(exe)
        .args([
            "--exact",
            "a_tied_child_gets_sigterm_when_its_parent_is_killed",
            "--test-threads=1",
        ])
        .env(PARENT, &file)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap_or_else(|e| panic!("{e}"));
    let deadline = Instant::now() + Duration::from_secs(10);
    let child: i32 = loop {
        if let Some(pid) = std::fs::read_to_string(&file)
            .ok()
            .and_then(|pid| pid.trim().parse().ok())
        {
            break pid;
        }
        assert!(Instant::now() < deadline, "the parent never started its child");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(alive(child), "the child {child} is not running");
    let _ = parent.kill();
    let _ = parent.wait();
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(child) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let ended = !alive(child);
    if !ended {
        // Clean up before failing: a stray `sleep 60` is harmless, but leave nothing.
        #[allow(clippy::disallowed_methods)]
        let _ = std::process::Command::new("kill")
            .args(["-9", &child.to_string()])
            .status();
    }
    let _ = std::fs::remove_file(&file);
    assert!(ended, "the child {child} outlived its killed parent");
}
