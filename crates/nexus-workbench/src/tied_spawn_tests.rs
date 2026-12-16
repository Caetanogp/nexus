use std::collections::HashMap;

use super::*;

fn shell(script: &str) -> Spawn {
    Spawn {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        env: HashMap::from([("PATH".into(), std::env::var("PATH").unwrap_or_default())]),
        cwd: std::env::temp_dir(),
    }
}

#[tokio::test]
async fn a_tied_agent_runs_and_is_reaped_like_any_other() {
    let child = spawn_tied(&shell("echo tied")).unwrap_or_else(|e| panic!("spawn: {e}"));
    let output = child.wait_with_output().await.unwrap_or_else(|e| panic!("wait: {e}"));
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "tied\n");
}

#[tokio::test]
async fn a_missing_folder_is_named_for_a_tied_agent_too() {
    let mut spec = shell("true");
    spec.cwd = std::env::temp_dir().join("nexus-no-such-folder-for-a-tied-agent");
    let error = spawn_tied(&spec).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(error.contains("does not exist"), "{error}");
}

/// Linux sends the parent-death signal when the thread that forked the agent ends. A tied agent started from a short
/// thread still runs after that thread ended.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_tied_agent_outlives_the_thread_that_asked_for_it() {
    let runtime = tokio::runtime::Handle::current();
    let mut child = std::thread::spawn(move || {
        let _entered = runtime.enter();
        spawn_tied(&shell("exec sleep 30")).unwrap_or_else(|e| panic!("spawn: {e}"))
    })
    .join()
    .unwrap_or_else(|_| panic!("the asking thread panicked"));
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let running = matches!(child.try_wait(), Ok(None));
    let _ = child.kill().await;
    assert!(running, "a tied agent ended with the thread that asked for it");
}
