use super::*;

fn repository() -> Repository {
    Repository::from_url("https://github.com/acme/app").expect("a hosted repository")
}

fn laptop(root: &std::path::Path) -> Store {
    let store = Store::new(root.join("laptop"));
    store.set_enabled(true).expect("memory on");
    store
}

fn agent() -> Source {
    Source::Session {
        agent: "claude".into(),
        session: "t1".into(),
    }
}

/// The change a call makes on a machine whose copy holds `notes`.
fn call(notes: &CloudNotes, name: &str, arguments: Value) -> Result<QueuedChange, String> {
    QueuedChange::from_call(name, &arguments, &notes.notes, Some(&repository()), ("claude", "t1"))
}

fn copy(store: &Store) -> CloudNotes {
    store
        .cloud_notes(Some(&repository()), Sharing::Shared)
        .expect("read")
        .expect("memory is on")
}

fn apply(store: &Store, change: &QueuedChange) -> Applied {
    store
        .apply_queued(change, Some(&repository()), Sharing::Shared)
        .expect("judged")
}

fn texts(notes: &[Entry]) -> Vec<&str> {
    notes.iter().map(|note| note.text.as_str()).collect()
}

#[test]
fn changes_apply_in_order_and_the_machine_shows_them_meanwhile() {
    let tmp = tempfile::tempdir().expect("a folder");
    let store = laptop(tmp.path());
    let old = store.remember(Scope::Shared, agent(), "Old").expect("a note");
    let gone = store
        .remember(repository().scope(), agent(), "Drop me")
        .expect("a note");
    let sent = copy(&store);

    let new = call(&sent, "remember", json!({"text": " New ", "scope": "repository"})).expect("kept");
    let mut changes = vec![new.clone()];
    let shown = sent.clone().with_queued(&changes);
    // A queued note can be edited before the app ever saw it, twice.
    changes.push(call(&shown, "edit", json!({"id": new.id, "text": "Newer"})).expect("kept"));
    let shown = sent.clone().with_queued(&changes);
    changes.push(call(&shown, "edit", json!({"id": new.id, "text": "Newest"})).expect("kept"));
    changes.push(call(&shown, "edit", json!({"id": old.id, "text": "Old, edited"})).expect("kept"));
    changes.push(call(&shown, "forget", json!({"id": gone.id})).expect("kept"));

    let shown = sent.with_queued(&changes);
    let mut seen = texts(&shown.notes);
    seen.sort_unstable();
    assert_eq!(seen, ["Newest", "Old, edited"]);
    // Showing them again, on what already has them, changes nothing.
    let again = shown.clone().with_queued(&changes);
    assert_eq!(texts(&again.notes), texts(&shown.notes));

    for change in &changes {
        assert_eq!(apply(&store, change), Applied::Done);
    }
    let left = copy(&store).notes;
    let mut saved = texts(&left);
    saved.sort_unstable();
    assert_eq!(saved, ["Newest", "Old, edited"]);
    let note = left
        .iter()
        .find(|note| note.id == new.id)
        .expect("the queued note's id");
    assert_eq!(note.scope, repository().scope());
    assert_eq!(note.source, agent());
}

#[test]
fn a_change_applies_once_even_when_the_answer_was_lost() {
    let tmp = tempfile::tempdir().expect("a folder");
    let store = laptop(tmp.path());
    let saved = call(&CloudNotes::default(), "remember", json!({"text": "Once"})).expect("kept");
    assert_eq!(apply(&store, &saved), Applied::Done);
    assert_eq!(apply(&store, &saved), Applied::Done);
    assert_eq!(copy(&store).notes.len(), 1);

    // The person deleted it before the app asked again: it stays deleted.
    assert!(store.forget_by_id(saved.id).expect("deleted"));
    assert_eq!(apply(&store, &saved), Applied::Done);
    assert!(copy(&store).notes.is_empty());

    // The app stopped after the write and before it remembered the change: the second try finds it done.
    let note = store.remember(Scope::Shared, agent(), "A").expect("a note");
    let edit = call(&copy(&store), "edit", json!({"id": note.id, "text": "B"})).expect("kept");
    assert_eq!(apply(&store, &edit), Applied::Done);
    std::fs::remove_file(store.root().join(APPLIED_FILE)).expect("forgot the ids");
    assert_eq!(apply(&store, &edit), Applied::Done);
    assert_eq!(texts(&copy(&store).notes), ["B"]);
}

#[test]
fn the_persons_version_wins() {
    let tmp = tempfile::tempdir().expect("a folder");
    let store = laptop(tmp.path());
    let note = store.remember(Scope::Shared, agent(), "Theirs").expect("a note");
    let sent = copy(&store);
    let edit = call(&sent, "edit", json!({"id": note.id, "text": "Agent's"})).expect("kept");
    let forget = call(&sent, "forget", json!({"id": note.id})).expect("kept");

    store.edit_by_id(note.id, "Theirs, changed").expect("edited");
    for change in [&edit, &forget] {
        assert!(matches!(apply(&store, change), Applied::LeftOut(_)));
    }
    assert_eq!(texts(&copy(&store).notes), ["Theirs, changed"]);
    // The machine shows the person's version too, once it has it.
    let shown = copy(&store).with_queued(&[edit.clone(), forget]);
    assert_eq!(texts(&shown.notes), ["Theirs, changed"]);

    // A deleted note does not come back.
    store.forget_by_id(note.id).expect("deleted");
    assert!(matches!(apply(&store, &edit), Applied::LeftOut(_)));
    assert!(copy(&store).notes.is_empty());
}

#[test]
fn the_persons_choices_hold_for_queued_changes() {
    let tmp = tempfile::tempdir().expect("a folder");
    let store = laptop(tmp.path());
    let none = CloudNotes::default();
    assert_eq!(
        call(&none, "remember", json!({"text": "x", "scope": "personal"})),
        Err(tools::PERSONAL_REFUSAL.into())
    );
    assert!(call(&none, "remember", json!({"text": "  "})).is_err());
    assert!(call(&none, "remember", json!({"text": "x", "scope": "all"})).is_err());
    assert!(call(&none, "recall", json!({})).is_err());
    let nowhere = json!({"text": "x", "scope": "repository"});
    assert!(QueuedChange::from_call("remember", &nowhere, &[], None, ("claude", "t1")).is_err());
    // A note the machine does not hold has no fingerprint, so its change is refused at once.
    assert_eq!(
        call(&none, "forget", json!({"id": Uuid::new_v4()})),
        Err(tools::NOT_FOUND.into())
    );

    // The project keeps notes to its repository: a shared note goes there too.
    let shared = call(&none, "remember", json!({"text": "x", "scope": "shared"})).expect("kept");
    let off = store.apply_queued(&shared, Some(&repository()), Sharing::Off);
    assert!(matches!(off, Ok(Applied::LeftOut(_))));
    let kept = store.apply_queued(&shared, Some(&repository()), Sharing::Repository);
    assert_eq!(kept.expect("judged"), Applied::Done);
    assert_eq!(copy(&store).notes[0].scope, repository().scope());

    // A personal note is out of reach, even by its id and its words.
    let mine = store.remember(Scope::Personal, Source::Person, "Mine").expect("a note");
    let leaked = CloudNotes {
        notes: vec![mine.clone()],
        left_out: 0,
    };
    let edit = call(&leaked, "edit", json!({"id": mine.id, "text": "Not mine"})).expect("kept");
    let forget = call(&leaked, "forget", json!({"id": mine.id})).expect("kept");
    assert!(matches!(apply(&store, &edit), Applied::LeftOut(_)));
    apply(&store, &forget);
    let personal = store.all_entries().expect("read").entries;
    assert!(personal.iter().any(|note| note.id == mine.id && note.text == mine.text));

    store.set_enabled(false).expect("off");
    let late = call(&none, "remember", json!({"text": "late"})).expect("kept");
    assert!(matches!(apply(&store, &late), Applied::LeftOut(_)));
}

#[test]
fn the_queue_survives_a_restart_is_private_and_is_bounded() {
    let tmp = tempfile::tempdir().expect("a folder");
    let path = tmp.path().join("memory-queue.json");
    let queue = ChangeQueue::new(path.clone());
    let note = |text: &str| call(&CloudNotes::default(), "remember", json!({ "text": text })).expect("kept");
    let (first, second) = (note("first"), note("second"));
    queue.push(first.clone()).expect("kept");
    queue.push(second.clone()).expect("kept");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).expect("the file").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let reopened = ChangeQueue::new(path.clone());
    assert_eq!(reopened.changes().expect("read"), [first.clone(), second.clone()]);
    assert_eq!(
        reopened.push(note(&"x".repeat(QUEUE_BYTES))),
        Err(tools::TOO_LARGE.into())
    );
    let half = note(&"x".repeat(QUEUE_BYTES / 2));
    reopened.push(half.clone()).expect("kept");
    assert_eq!(
        reopened.push(note(&"x".repeat(QUEUE_BYTES / 2))),
        Err(tools::QUEUE_FULL.into())
    );
    reopened.done(half.id).expect("removed");
    reopened.done(first.id).expect("removed");
    reopened.done(first.id).expect("gone already");
    assert_eq!(reopened.changes().expect("read"), std::slice::from_ref(&second));
    reopened.done(second.id).expect("removed");
    assert!(!path.exists());

    for _ in 0..QUEUE_CHANGES {
        queue.push(note("n")).expect("kept");
    }
    assert_eq!(queue.push(note("n")), Err(tools::QUEUE_FULL.into()));
    assert_eq!(queue.changes().expect("read").len(), QUEUE_CHANGES);
}

/// The folder sync really opens the folder: a sync that did nothing would pass every other test.
#[cfg(unix)]
#[test]
fn the_queue_syncs_the_folder_that_holds_it() {
    let tmp = tempfile::tempdir().expect("a folder");
    let path = tmp.path().join("memory-queue.json");
    sync_parent(&path).expect("the folder syncs");
    let gone = tmp.path().join("gone").join("memory-queue.json");
    assert_eq!(
        sync_parent(&gone).map_err(|error| error.kind()),
        Err(io::ErrorKind::NotFound)
    );
}

#[test]
fn a_retry_after_a_failed_folder_sync_syncs_the_folder_again() {
    let tmp = tempfile::tempdir().expect("a folder");
    let path = tmp.path().join("memory-queue.json");
    let queue = ChangeQueue::new(path.clone());
    let change = call(&CloudNotes::default(), "remember", json!({ "text": "kept" })).expect("kept");
    queue.push(change.clone()).expect("kept");
    let failing = |_: &std::path::Path| Err(io::Error::other("the disk is gone"));
    assert!(queue.done_with(change.id, failing).is_err());
    assert!(!path.exists(), "the change was removed before the sync failed");
    let synced = std::cell::Cell::new(0);
    let counting = |_: &std::path::Path| {
        synced.set(synced.get() + 1);
        Ok(())
    };
    queue.done_with(change.id, counting).expect("the retry succeeds");
    assert_eq!(synced.get(), 1, "the retry synced the folder");
    // A queue whose folder never existed has nothing to bring back.
    let never = ChangeQueue::new(tmp.path().join("never").join("memory-queue.json"));
    never.done(change.id).expect("nothing was queued there");
}
