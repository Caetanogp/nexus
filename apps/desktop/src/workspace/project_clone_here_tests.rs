//! The set-up dialog (`project_clone_here.rs`) with a stand-in cloner: every repository clones into the one folder,
//! a failure leaves the others going, and Retry clones only the failed one.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gpui_kit::{AppContext as _, Entity, TestAppContext};

use super::project_clone_here::{CloneHereDialog, CloneHereEvent, clone_label};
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
        dialog.chosen_folder = Some(folder);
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
fn every_repository_clones_into_the_one_folder(cx: &mut TestAppContext) {
    let folder = temp("all");
    let cloned = Arc::new(Mutex::new(Vec::new()));
    let (dialog, events) = dialog(cx, folder.clone(), cloner(Arc::default(), cloned.clone()));
    dialog.update(cx, |dialog, cx| dialog.start(cx));
    cx.run_until_parked();
    assert_eq!(
        *cloned.lock().unwrap(),
        ["acme/checkout-web", "acme/checkout-api", "acme/web"],
        "all of them, not only the first"
    );
    for name in ["checkout-web", "checkout-api", "web"] {
        assert!(folder.join(name).is_dir());
    }
    assert_eq!(*events.lock().unwrap(), [CloneHereEvent::Ready(folder.clone())]);
    let _ = std::fs::remove_dir_all(folder);
}

#[gpui_kit::test]
fn a_failed_clone_leaves_the_others_and_retry_clones_only_it(cx: &mut TestAppContext) {
    let folder = temp("retry");
    let fail = Arc::new(Mutex::new(vec!["acme/checkout-api".to_string()]));
    let cloned = Arc::new(Mutex::new(Vec::new()));
    let (dialog, events) = dialog(cx, folder.clone(), cloner(fail, cloned.clone()));
    dialog.update(cx, |dialog, cx| dialog.start(cx));
    cx.run_until_parked();
    dialog.read_with(cx, |dialog, _| {
        let clones = dialog.clones.as_ref().unwrap();
        assert_eq!(clones.failed(), 1);
        assert!(matches!(
            clones.state("github.com/acme/checkout-api"),
            Some(CloneState::Failed(_))
        ));
        assert_eq!(clones.state("github.com/acme/web"), Some(&CloneState::Done));
    });
    assert!(events.lock().unwrap().is_empty(), "nothing opens until the person says");
    // The dialog can't close while git runs, but can now.
    dialog.update(cx, |dialog, cx| dialog.retry(cx));
    cx.run_until_parked();
    assert_eq!(cloned.lock().unwrap().len(), 3, "only the failed one again");
    assert_eq!(*events.lock().unwrap(), [CloneHereEvent::Ready(folder.clone())]);
    let _ = std::fs::remove_dir_all(folder);
}

#[gpui_kit::test]
fn the_folder_is_the_project_s_own_by_default(cx: &mut TestAppContext) {
    let dialog = cx.new(|cx| CloneHereDialog::new("chk".into(), "Checkout".into(), Vec::new(), cx));
    dialog.read_with(cx, |dialog, _| {
        let folder = dialog.folder().expect("a default folder");
        assert!(folder.ends_with("projects/Checkout"), "{folder:?}");
    });
}

#[test]
fn the_button_counts_the_repositories() {
    assert_eq!(clone_label(1).as_ref(), "Clone 1 repository");
    assert_eq!(clone_label(3).as_ref(), "Clone 3 repositories");
    assert_eq!(clone_label(0).as_ref(), "Make the folder");
}
