//! The set-up dialog (`project_clone_here.rs`) with a stand-in cloner: it clones every repository into the one folder
//! and says Ready; a failure leaves the others going and Try again clones only it; Cancel closes it mid-clone. The
//! setup runs once in the folder after the clones and before Ready, and a failed one still reaches Ready.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gpui_kit::{AppContext as _, Entity, TestAppContext};

use super::project_clone_here::{CloneHereDialog, CloneHereEvent, Phase};
use crate::models::local_clone::{CloneState, Cloner};

/// Clones by making `<folder>/<name>`; a name in `fail` fails once.
fn cloner(fail: Arc<Mutex<Vec<String>>>, cloned: Arc<Mutex<Vec<String>>>) -> Cloner {
    Arc::new(
        move |full_name: &str, folder: &Path, _: &(dyn Fn(String, Option<u8>) + Sync)| {
            let mut failing = fail.lock().unwrap();
            if let Some(at) = failing.iter().position(|name| name == full_name) {
                failing.remove(at);
                return Err("Repository not found".into());
            }
            let name = full_name.rsplit('/').next().unwrap();
            std::fs::create_dir_all(folder.join(name)).map_err(|error| error.to_string())?;
            cloned.lock().unwrap().push(full_name.to_string());
            Ok(())
        },
    )
}

fn dialog(
    cx: &mut TestAppContext,
    folder: PathBuf,
    cloner: Cloner,
) -> (Entity<CloneHereDialog>, Arc<Mutex<Vec<CloneHereEvent>>>) {
    let events = Arc::new(Mutex::new(Vec::new()));
    let seen = events.clone();
    // Only the dialog's model: no window, so nothing draws.
    let dialog = cx.new(move |cx| {
        let mut dialog = CloneHereDialog::new(
            "chk".into(),
            "Checkout".into(),
            vec![
                ("github.com/acme/checkout-web".into(), "acme/checkout-web".into()),
                ("github.com/acme/checkout-api".into(), "acme/checkout-api".into()),
                ("github.com/acme/web".into(), "acme/web".into()),
            ],
            cx,
        );
        dialog.cloner = cloner;
        dialog.folder = Some(folder);
        let seen = seen.clone();
        cx.subscribe_self(move |_, event: &CloneHereEvent, _| seen.lock().unwrap().push(event.clone()))
            .detach();
        dialog
    });
    (dialog, events)
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nexus-clone-here-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[gpui_kit::test]
fn cloning_ends_ready_with_every_repository_in_the_one_folder(cx: &mut TestAppContext) {
    let folder = temp("all");
    let cloned = Arc::new(Mutex::new(Vec::new()));
    let (dialog, events) = dialog(cx, folder.clone(), cloner(Arc::default(), cloned.clone()));
    dialog.read_with(cx, |dialog, _| assert_eq!(dialog.phase(), Phase::Idle));
    dialog.update(cx, |dialog, cx| {
        dialog.start(cx);
        assert_eq!(dialog.phase(), Phase::Cloning);
    });
    cx.run_until_parked();
    assert_eq!(
        *cloned.lock().unwrap(),
        ["acme/checkout-web", "acme/checkout-api", "acme/web"],
        "all of them, not only the first"
    );
    for name in ["checkout-web", "checkout-api", "web"] {
        assert!(folder.join(name).is_dir());
    }
    dialog.read_with(cx, |dialog, _| assert_eq!(dialog.phase(), Phase::Done));
    assert_eq!(*events.lock().unwrap(), [CloneHereEvent::Ready(folder.clone())]);
    let _ = std::fs::remove_dir_all(folder);
}

#[gpui_kit::test]
fn a_failed_clone_leaves_the_others_and_try_again_clones_only_it(cx: &mut TestAppContext) {
    let folder = temp("retry");
    let fail = Arc::new(Mutex::new(vec!["acme/checkout-api".to_string()]));
    let cloned = Arc::new(Mutex::new(Vec::new()));
    let (dialog, events) = dialog(cx, folder.clone(), cloner(fail, cloned.clone()));
    dialog.update(cx, |dialog, cx| dialog.start(cx));
    cx.run_until_parked();
    dialog.read_with(cx, |dialog, _| {
        assert_eq!(dialog.phase(), Phase::Failed);
        let clones = dialog.clones.as_ref().unwrap();
        assert!(matches!(
            clones.state("github.com/acme/checkout-api"),
            Some(CloneState::Failed(_))
        ));
        assert_eq!(clones.state("github.com/acme/web"), Some(&CloneState::Done));
    });
    assert!(
        events.lock().unwrap().is_empty(),
        "nothing opens with a repository missing"
    );
    dialog.update(cx, |dialog, cx| dialog.retry(cx));
    cx.run_until_parked();
    assert_eq!(cloned.lock().unwrap().len(), 3, "only the failed one again");
    assert_eq!(*events.lock().unwrap(), [CloneHereEvent::Ready(folder.clone())]);
    let _ = std::fs::remove_dir_all(folder);
}

#[gpui_kit::test]
fn cancel_closes_it_while_it_clones(cx: &mut TestAppContext) {
    let folder = temp("cancel");
    let (dialog, events) = dialog(cx, folder.clone(), cloner(Arc::default(), Arc::default()));
    dialog.update(cx, |dialog, cx| {
        dialog.start(cx);
        // A click away minimizes while it clones; Cancel closes it.
        dialog.close(cx);
        assert!(dialog.minimized.is_some());
        dialog.cancel(cx);
    });
    cx.run_until_parked();
    assert_eq!(
        *events.lock().unwrap(),
        [CloneHereEvent::Minimized, CloneHereEvent::Closed],
        "no Ready after Cancel"
    );
    let _ = std::fs::remove_dir_all(folder);
}

#[gpui_kit::test]
fn minimized_it_clones_on_and_says_where_it_is(cx: &mut TestAppContext) {
    let folder = temp("minimize");
    let (dialog, events) = dialog(cx, folder.clone(), cloner(Arc::default(), Arc::default()));
    dialog.update(cx, |dialog, cx| {
        // Nothing to minimize before it clones.
        dialog.minimize(cx);
        assert!(dialog.minimized.is_none());
        dialog.start(cx);
        let (now, done, total) = dialog.progress();
        assert_eq!((now.as_ref(), done, total), ("Cloning acme/checkout-web", 0, 3));
        dialog.minimize(cx);
        dialog.minimize(cx);
        assert!(dialog.minimized.is_some());
    });
    cx.run_until_parked();
    assert_eq!(
        *events.lock().unwrap(),
        [CloneHereEvent::Minimized, CloneHereEvent::Ready(folder.clone())],
        "once, and the clones went on to Ready"
    );
    dialog.update(cx, |dialog, cx| {
        assert_eq!(dialog.progress().1, 3);
        // Its exit fade ends, then it draws nothing; the chip brings it back.
        let later = dialog.minimized.unwrap() + crate::motion::UI_EXIT;
        assert!(dialog.hidden(later));
        dialog.restore(cx);
        assert!(dialog.minimized.is_none());
        assert!(!dialog.hidden(later));
    });
    let _ = std::fs::remove_dir_all(folder);
}

/// The setup step. Windows skips the Nexus default (it is `sh`), so these run elsewhere.
#[cfg(not(windows))]
mod setup_step {
    use super::*;
    use nexus_workbench::event::SetupStatus;

    use super::super::folder_setup_run::{SetupRunner, ran};
    use super::super::project_clone_here_setup::SetupStep;

    /// A setup stand-in that says what it saw when it ran: the script, whether every repository was in, and whether
    /// Ready had gone yet. It ends as `status`.
    fn setup(
        status: SetupStatus,
        folder: PathBuf,
        events: Arc<Mutex<Vec<CloneHereEvent>>>,
        saw: Arc<Mutex<Vec<(String, bool, bool)>>>,
    ) -> SetupRunner {
        Arc::new(move |at: &Path, script: &str| {
            assert_eq!(at, folder, "it runs in the project's folder");
            let all_in = ["checkout-web", "checkout-api", "web"]
                .iter()
                .all(|name| at.join(name).is_dir());
            let ready = !events.lock().unwrap().is_empty();
            saw.lock().unwrap().push((script.to_string(), all_in, ready));
            ran(status, "npm ERR! missing lockfile\n")
        })
    }

    #[gpui_kit::test]
    fn the_setup_runs_in_the_folder_after_the_clones_and_before_ready(cx: &mut TestAppContext) {
        let folder = temp("setup");
        let (dialog, events) = dialog(cx, folder.clone(), cloner(Arc::default(), Arc::default()));
        let saw = Arc::new(Mutex::new(Vec::new()));
        dialog.update(cx, |dialog, cx| {
            dialog.setup_runner = setup(SetupStatus::Done, folder.clone(), events.clone(), saw.clone());
            dialog.start(cx);
        });
        cx.run_until_parked();
        // A folder that is no project yet runs the Nexus default, the same as the cloud's.
        assert_eq!(
            *saw.lock().unwrap(),
            [(nexus_workbench::default_setup::SCRIPT.to_string(), true, false)],
            "once, with every repository in, before Ready"
        );
        assert_eq!(*events.lock().unwrap(), [CloneHereEvent::Ready(folder.clone())]);
        dialog.read_with(cx, |dialog, _| {
            assert_eq!(dialog.phase(), Phase::Done);
            assert!(matches!(&dialog.setup, SetupStep::Ended(run) if !run.failed()));
            assert!(!dialog.setup_failed(), "the dialog goes with Ready");
        });
        let _ = std::fs::remove_dir_all(folder);
    }

    #[gpui_kit::test]
    fn a_failed_setup_still_reaches_ready_and_keeps_its_log(cx: &mut TestAppContext) {
        let folder = temp("setup-fails");
        let (dialog, events) = dialog(cx, folder.clone(), cloner(Arc::default(), Arc::default()));
        let saw = Arc::new(Mutex::new(Vec::new()));
        dialog.update(cx, |dialog, cx| {
            dialog.setup_runner = setup(SetupStatus::Failed, folder.clone(), events.clone(), saw.clone());
            dialog.start(cx);
        });
        cx.run_until_parked();
        assert_eq!(saw.lock().unwrap().len(), 1);
        assert_eq!(
            *events.lock().unwrap(),
            [CloneHereEvent::Ready(folder.clone())],
            "the session starts anyway"
        );
        dialog.read_with(cx, |dialog, _| {
            assert_eq!(dialog.phase(), Phase::Done);
            assert!(dialog.setup_failed(), "the dialog stays to say so");
            assert_eq!(dialog.setup.log(), Some("npm ERR! missing lockfile\n"));
        });
        // Close, once it said so.
        dialog.update(cx, |dialog, cx| dialog.close(cx));
        assert_eq!(
            *events.lock().unwrap(),
            [CloneHereEvent::Ready(folder.clone()), CloneHereEvent::Closed]
        );
        let _ = std::fs::remove_dir_all(folder);
    }
}

#[gpui_kit::test]
fn the_folder_is_the_project_s_default_one(cx: &mut TestAppContext) {
    let dialog = cx.new(|cx| CloneHereDialog::new("chk".into(), "Checkout".into(), Vec::new(), cx));
    dialog.read_with(cx, |dialog, _| {
        let folder = dialog.folder.clone().expect("a default folder");
        let name = folder.file_name().unwrap().to_string_lossy().into_owned();
        assert!(folder.parent().unwrap().ends_with("projects"), "{folder:?}");
        assert!(name == "Checkout" || name.starts_with("Checkout-"), "{folder:?}");
    });
}
