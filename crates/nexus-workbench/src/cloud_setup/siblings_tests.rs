use std::sync::{Arc, Condvar};
use std::time::Duration;

use super::*;
use crate::cloud_setup::tests::{NoToken, dir, sibling};
use crate::cloud_setup::{Checkout, Start};

/// A setup that clones now, so that its progress shows.
fn cloning(home: &Path) -> Setup {
    let setup = Setup::default();
    let start = setup.claim("acme/web", home.join(".nexus/setup.json"), Arc::new(NoToken), home);
    assert_eq!(start, Some(Start::Clone));
    setup
}

fn ok(repo: &str) -> SiblingAuth {
    sibling(repo, Checkout::default(), Ok(auth()))
}

fn auth() -> GithubAuth {
    GithubAuth::new("ghs_secret123").unwrap_or_else(|| panic!("plain"))
}

/// Counts the clones that run at the same time. Each waits until `wanted` run, so clones one after another never
/// reach it. The wait has a limit only so that a defect fails the test instead of hanging it: a correct run never
/// waits for it.
struct Overlap {
    state: Mutex<(usize, usize)>,
    changed: Condvar,
    wanted: usize,
}

impl Overlap {
    fn new(wanted: usize) -> Self {
        Overlap {
            state: Mutex::new((0, 0)),
            changed: Condvar::new(),
            wanted,
        }
    }

    fn run(&self, dest: &Path) {
        let mut state = lock(&self.state);
        state.0 += 1;
        state.1 = state.1.max(state.0);
        self.changed.notify_all();
        let (mut state, _) = self
            .changed
            .wait_timeout_while(state, Duration::from_secs(60), |(_, most)| *most < self.wanted)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.0 -= 1;
        drop(state);
        std::fs::create_dir_all(dest.join(".git")).unwrap_or_else(|e| panic!("{e}"));
    }

    fn most(&self) -> usize {
        lock(&self.state).1
    }
}

/// Two siblings clone at the same time, and one that fails is still left out, with why, while the others clone.
#[test]
fn siblings_clone_at_the_same_time_and_a_failed_one_is_left_out() {
    let home = dir("siblings-together");
    let setup = cloning(&home);
    let overlap = Overlap::new(2);
    let stages = Mutex::new(Vec::new());
    let fetch = |plan: &clone::Plan, dest: &Path, _: &str, _: &GithubAuth, _: &dyn Fn(Progress)| {
        if plan.name == "gone" {
            return Err("could not clone gone".to_string());
        }
        overlap.run(dest);
        lock(&stages).extend(setup.stage().map(|progress| progress.stage));
        Ok(())
    };
    let siblings = [
        ok("acme/api"),
        ok("acme/gone"),
        ok("acme/docs"),
        sibling("acme/secret", Checkout::default(), Err("No access: refused".into())),
    ];
    clone_siblings(&setup, &siblings, "~", &home, "", &fetch);

    assert!(overlap.most() >= 2, "two clones ran at the same time");
    assert!(home.join("api/.git").is_dir() && home.join("docs/.git").is_dir());
    let left: Vec<_> = setup.left_out().into_iter().map(|out| (out.repo, out.reason)).collect();
    assert_eq!(
        left,
        [
            ("acme/gone".to_string(), "could not clone gone".to_string()),
            ("acme/secret".to_string(), "No access: refused".to_string()),
        ]
    );
    let mut folders = setup.sibling_folders();
    folders.sort();
    assert_eq!(folders, [home.join("api"), home.join("docs")]);
    let stages = lock(&stages).clone();
    assert!(
        stages
            .iter()
            .any(|stage| stage.starts_with("Cloning acme/") && stage.contains(", ")),
        "the progress names the clones that run together: {stages:?}"
    );
    let _ = std::fs::remove_dir_all(&home);
}

/// No more than [`AT_ONCE`] clones run at the same time.
#[test]
fn no_more_than_four_clone_at_the_same_time() {
    let home = dir("siblings-bound");
    let setup = cloning(&home);
    let overlap = Overlap::new(AT_ONCE);
    let fetch = |_: &clone::Plan, dest: &Path, _: &str, _: &GithubAuth, _: &dyn Fn(Progress)| {
        overlap.run(dest);
        Ok(())
    };
    let siblings: Vec<_> = (0..AT_ONCE + 2).map(|n| ok(&format!("acme/r{n}"))).collect();
    clone_siblings(&setup, &siblings, "~", &home, "", &fetch);

    assert_eq!(overlap.most(), AT_ONCE);
    assert!(setup.left_out().is_empty());
    assert_eq!(setup.sibling_folders().len(), AT_ONCE + 2);
    let _ = std::fs::remove_dir_all(&home);
}

/// Siblings that fail late and early are left out in the siblings' order, not in the order they failed.
#[test]
fn the_left_out_keep_the_siblings_order() {
    let home = dir("siblings-order");
    let setup = cloning(&home);
    let fetch = |plan: &clone::Plan, _: &Path, _: &str, _: &GithubAuth, _: &dyn Fn(Progress)| {
        if plan.name == "slow" {
            std::thread::sleep(Duration::from_millis(100));
        }
        Err(format!("could not clone {}", plan.name))
    };
    clone_siblings(&setup, &[ok("acme/slow"), ok("acme/fast")], "~", &home, "", &fetch);
    let left: Vec<_> = setup.left_out().into_iter().map(|out| out.repo).collect();
    assert_eq!(left, ["acme/slow", "acme/fast"]);
    let _ = std::fs::remove_dir_all(&home);
}

/// One clone shows git's own progress, as before. When one of two ends, the other's last progress shows again.
#[test]
fn one_clone_shows_gits_progress() {
    let home = dir("siblings-alone");
    let setup = cloning(&home);
    let seen = Mutex::new(None);
    let fetch = |_: &clone::Plan, dest: &Path, _: &str, _: &GithubAuth, progress: &dyn Fn(Progress)| {
        *lock(&seen) = setup.stage();
        let at = Progress {
            stage: "Receiving objects".into(),
            percent: Some(40),
        };
        progress(at.clone());
        assert_eq!(setup.stage(), Some(at));
        std::fs::create_dir_all(dest.join(".git")).map_err(|e| e.to_string())
    };
    clone_siblings(&setup, &[ok("acme/api")], "~", &home, "", &fetch);
    assert_eq!(lock(&seen).clone(), Some(Progress::stage("Cloning acme/api")));

    let running = Running::new(&setup);
    let at = Progress {
        stage: "Receiving objects".into(),
        percent: Some(45),
    };
    running.start("acme/a");
    running.start("acme/b");
    running.report("acme/b", at.clone());
    assert_eq!(setup.stage(), Some(Progress::stage("Cloning acme/a, acme/b")));
    running.stop("acme/a");
    assert_eq!(setup.stage(), Some(at));
    let _ = std::fs::remove_dir_all(&home);
}

/// Two siblings with one folder clone one after another, as before: the second finds the first's clone there and is
/// left out, but clones when the first failed.
#[test]
fn siblings_with_one_folder_clone_in_turn() {
    let home = dir("siblings-same");
    let setup = cloning(&home);
    let fetch = |_: &clone::Plan, dest: &Path, _: &str, _: &GithubAuth, _: &dyn Fn(Progress)| {
        std::fs::create_dir_all(dest.join(".git")).map_err(|e| e.to_string())
    };
    clone_siblings(&setup, &[ok("acme/api"), ok("other/api")], "~", &home, "", &fetch);
    let left: Vec<_> = setup.left_out().into_iter().map(|out| out.repo).collect();
    assert_eq!(left, ["other/api"]);
    assert_eq!(setup.sibling_folders(), [home.join("api")]);
    let _ = std::fs::remove_dir_all(&home);

    let home = dir("siblings-same-failed");
    let setup = cloning(&home);
    let fetch = |_: &clone::Plan, dest: &Path, _: &str, _: &GithubAuth, _: &dyn Fn(Progress)| {
        if dest.parent().is_some_and(|parent| parent.join("first-tried").exists()) {
            return std::fs::create_dir_all(dest.join(".git")).map_err(|e| e.to_string());
        }
        std::fs::write(home.join("first-tried"), "").map_err(|e| e.to_string())?;
        Err("could not clone".to_string())
    };
    clone_siblings(&setup, &[ok("acme/api"), ok("other/api")], "~", &home, "", &fetch);
    let left: Vec<_> = setup.left_out().into_iter().map(|out| out.repo).collect();
    assert_eq!(left, ["acme/api"]);
    assert!(home.join("api/.git").is_dir(), "the second clones into the free folder");
    let _ = std::fs::remove_dir_all(&home);
}
