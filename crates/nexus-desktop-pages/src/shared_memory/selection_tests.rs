use super::*;

#[test]
fn sidebar_clone_is_the_default_and_a_manual_choice_survives_reopening() {
    let temp = tempfile::tempdir().unwrap();
    let folders: Vec<_> = ["first", "second"]
        .map(|name| {
            let checkout = super::super::tests::git_checkout(temp.path(), name);
            super::super::tests::git(
                &checkout,
                &["remote", "add", "origin", "https://github.com/o/repository.git"],
            );
            checkout
        })
        .into();
    let key = "remote:github.com/o/repository";
    let mut selection = Selection {
        filter: Filter::Repository(key.into()),
        ..Selection::default()
    };

    selection.added.insert(key.into(), BTreeSet::from([folders[0].clone()]));
    let checkouts = selection.known(vec![folders[1].clone()]);
    assert_eq!(checkouts.for_repo(key), [folders[1].clone(), folders[0].clone()]);
    assert_eq!(checkouts.exchange_checkout(&selection), Some(folders[1].as_path()));

    selection.choose_folder(&folders[0]).unwrap();
    selection.choose_folder(&folders[1]).unwrap();
    selection.pick_checkout(&folders[0]).unwrap();
    let file = temp.path().join("selection.json");
    selection.write(&file).unwrap();
    let mut saved = Selection::read(&file);
    let checkouts = saved.known(Vec::new());
    assert_eq!(checkouts.for_repo(key), folders);
    assert_eq!(checkouts.exchange_checkout(&saved), Some(folders[0].as_path()));

    saved.filter = Filter::All;
    assert!(checkouts.exchange_checkout(&saved).is_none());
}

#[test]
fn writing_selection_drops_deleted_folders_and_keeps_existing_ones() {
    let temp = tempfile::tempdir().unwrap();
    let existing = temp.path().join("existing");
    let deleted = temp.path().join("deleted");
    std::fs::create_dir(&existing).unwrap();
    std::fs::create_dir(&deleted).unwrap();
    let mut selection = Selection {
        added: BTreeMap::from([
            ("one".into(), BTreeSet::from([existing.clone(), deleted.clone()])),
            ("two".into(), BTreeSet::from([deleted.clone()])),
        ]),
        remembered: BTreeMap::from([("one".into(), deleted.clone()), ("two".into(), deleted.clone())]),
        ..Selection::default()
    };

    std::fs::remove_dir(&deleted).unwrap();
    let file = temp.path().join("selection.json");
    selection.write(&file).unwrap();

    let saved = Selection::read(&file);
    assert_eq!(
        saved.added,
        BTreeMap::from([("one".into(), BTreeSet::from([existing]))])
    );
    assert!(saved.remembered.is_empty());
}

#[test]
fn a_saved_folder_from_an_earlier_version_selects_its_repository() {
    let temp = tempfile::tempdir().unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(temp.path())
            .status()
            .unwrap()
            .success()
    );
    let file = temp.path().join("selection.json");
    std::fs::write(&file, serde_json::to_vec(temp.path()).unwrap()).unwrap();
    let selection = Selection::read(&file);
    let known = selection.known(Vec::new());
    assert_eq!(
        known.exchange_checkout(&selection),
        Repository::checkout(temp.path()).as_deref()
    );
    assert!(matches!(selection.filter, Filter::Repository(_)));
}

#[test]
fn linked_worktrees_collapse_to_the_main_checkout_and_migrate_old_selections() {
    let temp = tempfile::tempdir().unwrap();
    let main = super::super::tests::git_checkout(temp.path(), "main");
    let linked = temp.path().join("linked");
    let git = |args: &[&str]| super::super::tests::git(&main, args);
    git(&["commit", "-q", "--allow-empty", "-m", "init"]);
    git(&["worktree", "add", "--detach", linked.to_str().unwrap()]);
    let key = super::super::tests::scope_key(&Repository::discover(&main).unwrap().scope());
    let file = temp.path().join("selection.json");
    let filter = Filter::Repository(key.clone());

    let old = serde_json::json!({
        "filter": filter,
        "added": { key.clone(): [&main, &linked] },
        "active": { key.clone(): &linked },
    });
    std::fs::write(&file, serde_json::to_vec(&old).unwrap()).unwrap();
    let mut selection = Selection::read(&file);
    assert_eq!(selection.filter, filter);
    assert_eq!(selection.added[&key], BTreeSet::from([main.clone()]));
    assert_eq!(selection.remembered[&key], main);
    let checkouts = selection.known(vec![linked, main.clone()]);
    assert_eq!(checkouts.for_repo(&key), std::slice::from_ref(&main));
    assert_eq!(checkouts.exchange_checkout(&selection), Some(main.as_path()));

    selection.write(&file).unwrap();
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(saved["remembered"][&key], serde_json::json!(main));
    assert!(saved.get("active").is_none());
}
