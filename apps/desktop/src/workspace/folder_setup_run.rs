//! A Gateway project's setup on this computer (`nexus_workbench::folder_setup`): it runs once in the project's folder,
//! right after the set-up dialog cloned its repos (`project_clone_here.rs`), and again on Run again in Project settings
//! › This computer (`project_page/computer_setup.rs`). The script runs here, off the UI thread; the runner keeps its
//! last run for the tab. A failed run never stops a session.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::BackgroundExecutor;
use nexus_workbench::default_setup::LocalSetup;
use nexus_workbench::event::SetupStatus;
use nexus_workbench::folder_setup::{self, FolderRun};

use crate::code_run::Projects;

/// What runs a script in a folder: the platform's shell, or a test's stand-in.
pub(crate) type SetupRunner = Arc<dyn Fn(&Path, &str) -> FolderRun + Send + Sync>;

/// The shell. Tests never run one unless they give their own: the setup then ends Done at once.
pub(crate) fn setup_runner() -> SetupRunner {
    if cfg!(test) {
        return Arc::new(|_, _| ran(SetupStatus::Done, ""));
    }
    Arc::new(folder_setup::run)
}

/// A run that ended with `status`, for tests and for a run that could not be kept.
pub(crate) fn ran(status: SetupStatus, log: &str) -> FolderRun {
    FolderRun {
        at_ms: 0,
        status,
        exit_code: (status == SetupStatus::Done).then_some(0),
        log: log.into(),
    }
}

/// The key a folder's last run is kept under: its real path, the same whichever way it was named.
pub(crate) fn folder_key(folder: &Path) -> String {
    std::fs::canonicalize(folder)
        .unwrap_or_else(|_| folder.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// The setup of a Gateway project's folder: the saved script of the project open on it, else the Nexus default. A
/// folder the set-up dialog just made is no project yet: it runs the default.
pub(crate) fn folder_setup(saved: Option<Option<String>>) -> LocalSetup {
    LocalSetup::of(saved.flatten(), true)
}

/// The script folder `folder` runs, read from the sessions' store. None: nothing runs (the default on Windows).
pub(crate) fn script_for(folder: &Path) -> Option<String> {
    let saved = (|| {
        let store = crate::local_store::open().ok()??;
        let id = store
            .project_at(&folder.to_string_lossy())
            .ok()
            .flatten()
            .or_else(|| store.project_at(&folder_key(folder)).ok().flatten())?;
        store.project_setup(&id).ok()
    })();
    folder_setup::runnable(&folder_setup(saved), cfg!(windows)).map(str::to_string)
}

/// How folder `folder`'s setup last ran, read from the sessions' store. None: it never ran here.
pub(crate) fn last_run(folder: &Path) -> Option<FolderRun> {
    let store = crate::local_store::open().ok()??;
    store.folder_setup_run(&folder_key(folder)).ok().flatten()
}

/// Runs `script` in `folder` off the UI thread, and has the runner keep the run (`projects`; None: not kept).
pub(crate) async fn run_and_keep(
    folder: PathBuf,
    script: String,
    runner: SetupRunner,
    projects: Option<Projects>,
    executor: BackgroundExecutor,
) -> FolderRun {
    let run = executor
        .spawn({
            let folder = folder.clone();
            async move { runner(&folder, &script) }
        })
        .await;
    if let Some(projects) = projects
        && let Ok(Err(error)) = projects.keep_folder_setup_run(folder_key(&folder), run.clone()).await
    {
        log::warn!("the setup's run was not kept: {error}");
    }
    run
}

/// The run's status in a word, for the tab and the dialog.
pub(crate) fn status_word(run: &FolderRun) -> &'static str {
    match run.status {
        SetupStatus::Done => "Done",
        SetupStatus::TimedOut => "Timed out",
        SetupStatus::Stopped => "Stopped",
        SetupStatus::Running => "Running",
        SetupStatus::Failed => "Failed",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gateway_folder_runs_its_saved_script_else_the_cloud_default() {
        assert_eq!(folder_setup(None), LocalSetup::Default, "a folder just made");
        assert_eq!(folder_setup(Some(None)), LocalSetup::Default, "no script saved");
        assert_eq!(
            folder_setup(Some(Some("make deps".into()))),
            LocalSetup::Saved("make deps".into())
        );
        assert_eq!(
            folder_setup(None).script(),
            Some(nexus_workbench::default_setup::SCRIPT)
        );
    }

    /// Run again runs the script in the folder once, off the UI thread, and answers with its run. With no runner to
    /// keep it, nothing is kept and nothing fails.
    #[gpui_kit::test]
    async fn run_again_runs_the_script_in_the_folder(cx: &mut gpui_kit::TestAppContext) {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let runner: SetupRunner = {
            let calls = calls.clone();
            Arc::new(move |folder: &Path, script: &str| {
                calls
                    .lock()
                    .expect("calls")
                    .push((folder.to_path_buf(), script.to_string()));
                ran(SetupStatus::Failed, "exit 1\n")
            })
        };
        let folder = PathBuf::from("/srv/shop");
        let run = run_and_keep(folder.clone(), "make deps".into(), runner, None, cx.executor()).await;
        assert_eq!(*calls.lock().expect("calls"), [(folder, "make deps".to_string())]);
        assert!(run.failed() && run.log == "exit 1\n");
    }

    #[test]
    fn a_folder_is_kept_under_its_real_path() {
        let missing = Path::new("/no/such/folder");
        assert_eq!(folder_key(missing), "/no/such/folder");
        let here = std::env::temp_dir();
        assert_eq!(
            folder_key(&here),
            std::fs::canonicalize(&here).expect("real").to_string_lossy()
        );
    }
}
