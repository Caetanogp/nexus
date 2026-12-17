//! A Gateway project's setup on this computer. The project's own copy is a folder that holds its repositories side by
//! side, with no worktrees: its setup runs once in that folder, right after the repositories are cloned, and again
//! when the person presses Run again. Its last run (when, how it ended, the end of its output) is kept per folder in the
//! store, for Project settings › This computer. A failed run never stops a session from starting.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::default_setup::{LocalSetup, PROJECT_ROOT};
use crate::event::SetupStatus;
use crate::process::Shell;

/// The most output a run keeps: its end, where a failure says why.
const KEPT: usize = 16 * 1024;

/// How a folder's setup last ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderRun {
    /// When it ended, in milliseconds since the Unix epoch.
    pub at_ms: i64,
    pub status: SetupStatus,
    pub exit_code: Option<i32>,
    /// The end of what it printed.
    pub log: String,
}

impl FolderRun {
    pub fn failed(&self) -> bool {
        self.status != SetupStatus::Done
    }
}

/// The script a folder's setup runs for `setup`. The Nexus default is `sh`, so on Windows (`windows`), where scripts
/// run in `cmd`, it is skipped and the reason logged.
pub fn runnable(setup: &LocalSetup, windows: bool) -> Option<&str> {
    if windows && setup.is_default() {
        eprintln!(
            "nexus-workbench: the Nexus default setup is an sh script; skipped on Windows, where setup runs in cmd"
        );
        return None;
    }
    setup.script()
}

/// Runs `script` in `folder` with the platform's shell, `NEXUS_PROJECT_ROOT` set to the folder, and waits for it
/// (until it is silent for [`crate::setup::SILENCE`]). Call it off the UI thread.
pub fn run(folder: &Path, script: &str) -> FolderRun {
    let place = [(PROJECT_ROOT.to_string(), folder.to_string_lossy().into_owned())];
    let spawn = crate::setup::shell_in(script, folder, &place, &Shell::Login);
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => {
            return ended(
                SetupStatus::Failed,
                None,
                format!("Could not start the setup: {error}\n"),
            );
        }
    };
    let mut log = String::new();
    let outcome = runtime.block_on(crate::setup::run_until_silent(
        &spawn,
        crate::setup::SILENCE,
        std::future::pending(),
        |output| keep(&mut log, &output),
    ));
    keep(&mut log, &outcome.rest);
    ended(outcome.status, outcome.exit_code, log)
}

fn ended(status: SetupStatus, exit_code: Option<i32>, log: String) -> FolderRun {
    let at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_millis();
    FolderRun {
        at_ms: i64::try_from(at_ms).unwrap_or(i64::MAX),
        status,
        exit_code,
        log,
    }
}

/// Adds `more` to `log`, keeping only its last [`KEPT`] bytes.
fn keep(log: &mut String, more: &str) {
    log.push_str(more);
    if log.len() > KEPT {
        let mut cut = log.len() - KEPT;
        while !log.is_char_boundary(cut) {
            cut += 1;
        }
        log.drain(..cut);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A fresh folder for one test, removed when it ends.
    struct Folder(std::path::PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("nexus-folder-setup-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("folder");
            // The shell's `pwd` reads the real path, without symbolic links (macOS's /var is one).
            Self(path.canonicalize().expect("real path"))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn runs_in_the_folder_with_the_project_root_and_keeps_the_output() {
        let folder = Folder::new("runs");
        std::fs::create_dir(folder.0.join("web")).expect("repo");
        let run = run(
            &folder.0,
            "for repo in */; do echo \"in $repo\"; done; echo \"$NEXUS_PROJECT_ROOT\"; pwd -P",
        );
        assert_eq!((run.status, run.exit_code), (SetupStatus::Done, Some(0)));
        assert!(run.log.contains("in web/"), "{}", run.log);
        let root = folder.0.to_string_lossy();
        assert_eq!(run.log.matches(root.as_ref()).count(), 2, "{}", run.log);
        assert!(!run.failed());
    }

    #[test]
    fn a_failing_script_is_a_failed_run_with_its_code() {
        let folder = Folder::new("fails");
        let run = run(&folder.0, "echo broken >&2; exit 3");
        assert_eq!((run.status, run.exit_code), (SetupStatus::Failed, Some(3)));
        assert!(run.log.contains("broken") && run.failed());
    }

    #[test]
    fn the_default_is_skipped_on_windows_but_a_saved_script_is_not() {
        assert_eq!(
            runnable(&LocalSetup::Default, false),
            Some(crate::default_setup::SCRIPT)
        );
        assert_eq!(runnable(&LocalSetup::Default, true), None);
        assert_eq!(runnable(&LocalSetup::Saved("npm ci".into()), true), Some("npm ci"));
        assert_eq!(runnable(&LocalSetup::None, false), None);
    }

    #[test]
    fn keeps_only_the_end_of_long_output() {
        let mut log = String::new();
        keep(&mut log, &"é".repeat(KEPT));
        keep(&mut log, "the error\n");
        assert!(log.len() <= KEPT && log.ends_with("the error\n"));
    }
}
