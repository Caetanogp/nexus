//! The Resources page's two actions that nothing else had: clear a worktree's build output (`wb_worktree_clear_output`)
//! and stop one command a session runs (`wb_process_stop`). Stopping a whole session is `wb_stop`, and removing a
//! worktree is `wb_worktree_remove`.

use std::path::{Path, PathBuf};

use crate::{Result, Workbench};

/// The variable every process of a session inherits from its harness.
const SESSION_VAR: &str = "NEXUS_SESSION_ID";

impl Workbench {
    /// Removes a worktree's build and dependency folders (`target/`, `dist/`, `node_modules/`), which the next build
    /// makes again. Only a worktree Nexus lists, and never while its agent runs. The bytes freed, as measured before.
    pub async fn clear_build_output(&self, path: &str) -> Result<u64> {
        let listed = self
            .worktrees()?
            .into_iter()
            .find(|listed| listed.path == path)
            .ok_or("That folder is not a worktree Nexus lists.")?;
        if listed.live {
            return Err("Its agent is running: stop the session first.".into());
        }
        let dir = PathBuf::from(path);
        tokio::task::spawn_blocking(move || clear_output(&dir))
            .await
            .map_err(|error| error.to_string())?
    }

    /// Stops one command of session `thread_id`, and what it started. The process must carry the session's mark, and so
    /// must its parent: the harness itself is the session's, and Stop on the session ends it.
    pub fn stop_process(&self, thread_id: &str, pid: u32) -> Result<()> {
        let own = |pid: u32| nexus_process_tree::env_value(pid, SESSION_VAR).as_deref() == Some(thread_id);
        if !own(pid) {
            return Err("That process is not this session's.".into());
        }
        let parents = nexus_resources::tree::parents().map_err(|error| error.to_string())?;
        if !parents.get(&pid).is_some_and(|parent| own(*parent)) {
            return Err("That process is the session's agent: stop the session instead.".into());
        }
        signal_all(&nexus_resources::tree::below(pid, &parents))
    }
}

fn clear_output(dir: &Path) -> Result<u64> {
    let mut freed = 0;
    for output in nexus_resources::disk::output_dirs(dir) {
        let bytes = nexus_resources::disk::dir_size(&output);
        std::fs::remove_dir_all(&output).map_err(|error| format!("Could not remove {}: {error}", output.display()))?;
        freed += bytes;
    }
    Ok(freed)
}

#[cfg(unix)]
fn signal_all(pids: &[u32]) -> Result<()> {
    use nix::sys::signal::{Signal, kill};
    use nix::unistd::Pid;
    for pid in pids {
        // One that already ended is gone, as asked.
        let _ = kill(Pid::from_raw(*pid as i32), Signal::SIGTERM);
    }
    Ok(())
}

#[cfg(not(unix))]
fn signal_all(_pids: &[u32]) -> Result<()> {
    Err("Stopping one command works on Linux and macOS only.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_removes_only_build_and_dependency_folders() {
        let dir = std::env::temp_dir().join(format!("nexus-clear-output-{}", std::process::id()));
        for folder in ["target/debug", "web/node_modules/x", "src"] {
            std::fs::create_dir_all(dir.join(folder)).expect("test setup");
        }
        std::fs::write(dir.join("target/debug/big"), vec![0u8; 64 * 1024]).expect("test setup");
        std::fs::write(dir.join("src/main.rs"), "fn main() {}").expect("test setup");
        let freed = clear_output(&dir).expect("test setup");
        assert!(freed >= 64 * 1024, "{freed}");
        assert!(!dir.join("target").exists());
        assert!(!dir.join("web/node_modules").exists());
        assert!(dir.join("web").exists());
        assert!(dir.join("src/main.rs").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_a_command_below_the_sessions_agent_stops() {
        // A harness stand-in with the mark, and a command under it.
        let mut harness = crate::process::command("sh")
            .args(["-c", "sleep 30 & wait"])
            .env(SESSION_VAR, "t_test")
            .spawn()
            .expect("test setup");
        let harness_pid = harness.id();
        // Wait for the child to be `sleep`: until it execs, it is a copy of the shell, mid-change.
        let is_sleep =
            |pid: u32| std::fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|comm| comm.trim() == "sleep");
        let command = (0..250)
            .find_map(|_| {
                std::thread::sleep(std::time::Duration::from_millis(20));
                let parents = nexus_resources::tree::parents().ok()?;
                parents
                    .iter()
                    .find(|(pid, parent)| **parent == harness_pid && is_sleep(**pid))
                    .map(|(pid, _)| *pid)
            })
            .expect("the command started");
        let own = |pid: u32| nexus_process_tree::env_value(pid, SESSION_VAR);
        assert_eq!(own(command).as_deref(), Some("t_test"));
        // The rule `stop_process` checks, without a Workbench: the command's parent carries the mark, the harness's
        // does not.
        let parents = nexus_resources::tree::parents().expect("test setup");
        assert_eq!(own(parents[&command]).as_deref(), Some("t_test"));
        assert_ne!(own(parents[&harness_pid]).as_deref(), Some("t_test"));
        signal_all(&nexus_resources::tree::below(command, &parents)).expect("test setup");
        // The harness's `wait` returns once its command ends.
        let status = harness.wait().expect("test setup");
        assert!(status.success());
    }
}
