use super::*;
use crate::tools::{self, AGENT_ENV, COPY_ENV, ROOT_ENV, SESSION_ENV, SHARING_ENV};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(cwd: &Path, args: &[&str]) {
    let output = Command::new("git").current_dir(cwd).args(args).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
}

/// A checkout at `root/name` with `origin`.
fn checkout(root: &Path, name: &str, origin: &str) -> (PathBuf, Repository) {
    let path = root.join(name);
    std::fs::create_dir_all(&path).unwrap();
    git(&path, &["init", "-q"]);
    git(&path, &["remote", "add", "origin", origin]);
    let repository = Repository::discover(&path).unwrap();
    (path, repository)
}

fn laptop(root: &Path) -> Store {
    let store = Store::new(root.join("laptop-memory"));
    store.set_enabled(true).unwrap();
    store
}

/// The memory tools of a local session in mode `sharing`.
fn local_session(store: &Store, cwd: &Path, sharing: &str) -> tools::Session {
    let env = |name: &str| match name {
        ROOT_ENV => Some(store.root().display().to_string()),
        AGENT_ENV => Some("claude".into()),
        SESSION_ENV => Some("laptop".into()),
        SHARING_ENV => Some(sharing.into()),
        _ => None,
    };
    tools::Session::from_mcp_env(cwd, &env).expect("memory tools")
}

/// The memory tools of a cloud session, as the machine's host starts them.
fn cloud_session(copy: &Path, cwd: &Path) -> tools::Session {
    let env = |name: &str| match name {
        ROOT_ENV => Some(copy.display().to_string()),
        COPY_ENV => Some("1".into()),
        AGENT_ENV => Some("claude".into()),
        SESSION_ENV => Some("cloud".into()),
        _ => None,
    };
    tools::Session::from_mcp_env(cwd, &env).expect("memory tools in a cloud session")
}

/// As the copy crosses the relay: JSON there and back.
fn over_the_wire(copy: &CloudNotes) -> CloudNotes {
    serde_json::from_value(serde_json::to_value(copy).unwrap()).unwrap()
}

fn texts(answer: &Value) -> Vec<String> {
    let notes = answer.get("notes").unwrap_or(answer);
    notes
        .as_array()
        .unwrap()
        .iter()
        .map(|note| note["text"].as_str().or(note["preview"].as_str()).unwrap().to_string())
        .collect()
}

fn agent() -> Source {
    Source::Session {
        agent: "codex".into(),
        session: "s".into(),
    }
}

#[test]
fn a_cloud_session_recalls_a_note_saved_locally() {
    let tmp = tempfile::tempdir().unwrap();
    let store = laptop(tmp.path());
    // The laptop's checkout uses SSH; the machine clones over HTTPS. Both name the same repository.
    let (here, repository) = checkout(&tmp.path().join("laptop"), "app", "git@github.com:Acme/App.git");
    let (other, _) = checkout(&tmp.path().join("laptop"), "site", "https://github.com/acme/site");
    let local = local_session(&store, &here, "shared");
    local
        .call("remember", &json!({"text": "Run the database tests with just db-test"}))
        .unwrap();
    local
        .call(
            "remember",
            &json!({"text": "The app builds with pnpm", "scope": "repository"}),
        )
        .unwrap();
    store
        .remember(Scope::Personal, Source::Person, "My own reminder")
        .unwrap();
    local_session(&store, &other, "shared")
        .call(
            "remember",
            &json!({"text": "The site deploys on Fridays", "scope": "repository"}),
        )
        .unwrap();

    let copy = store.cloud_notes(Some(&repository), Sharing::Shared).unwrap().unwrap();
    let machine = Store::new(tmp.path().join("machine-memory"));
    machine.install_copy(&over_the_wire(&copy)).unwrap();
    let (clone, _) = checkout(&tmp.path().join("machine"), "app", "https://github.com/acme/app");
    let cloud = cloud_session(machine.root(), &clone);

    let found = cloud.call("recall", &json!({"query": "database tests"})).unwrap();
    assert_eq!(texts(&found), ["Run the database tests with just db-test"]);
    let found = cloud.call("recall", &json!({"query": "pnpm"})).unwrap();
    assert_eq!(texts(&found), ["The app builds with pnpm"]);
    // Shared and this repository's notes; never the person's own, never another repository's.
    let mut all = texts(&cloud.call("recall", &json!({})).unwrap());
    all.sort();
    assert_eq!(
        all,
        ["Run the database tests with just db-test", "The app builds with pnpm"]
    );
    // A note read by ID comes whole.
    let id = copy.notes[0].id.to_string();
    let note = cloud.call("recall", &json!({"id": id})).unwrap();
    assert_eq!(note["id"], id);
}

#[test]
fn personal_notes_never_go() {
    let tmp = tempfile::tempdir().unwrap();
    let store = laptop(tmp.path());
    let (_, repository) = checkout(tmp.path(), "app", "https://github.com/acme/app");
    store.remember(Scope::Personal, Source::Person, "Mine").unwrap();
    store.remember(Scope::Shared, agent(), "Ours").unwrap();
    for sharing in [Sharing::Shared, Sharing::Repository] {
        let copy = store.cloud_notes(Some(&repository), sharing).unwrap().unwrap();
        assert!(copy.notes.iter().all(|note| note.scope != Scope::Personal));
    }
    // A personal note in what the app sent is not kept on the machine.
    let mut sent = store.cloud_notes(None, Sharing::Shared).unwrap().unwrap();
    sent.notes
        .push(store.remember(Scope::Personal, Source::Person, "Slipped in").unwrap());
    let machine = Store::new(tmp.path().join("machine"));
    machine.install_copy(&sent).unwrap();
    let kept = machine.entries(None).unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].text, "Ours");
}

#[test]
fn memory_off_sends_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let store = laptop(tmp.path());
    let (_, repository) = checkout(tmp.path(), "app", "https://github.com/acme/app");
    store.remember(Scope::Shared, agent(), "Shared fact").unwrap();
    store.remember(repository.scope(), agent(), "Repository fact").unwrap();

    // The project's Memory off.
    assert!(store.cloud_notes(Some(&repository), Sharing::Off).unwrap().is_none());
    // This repository only: no other project's shared notes.
    let only = store
        .cloud_notes(Some(&repository), Sharing::Repository)
        .unwrap()
        .unwrap();
    assert_eq!(
        only.notes.iter().map(|note| note.text.as_str()).collect::<Vec<_>>(),
        ["Repository fact"]
    );
    // Shared memory off.
    store.set_enabled(false).unwrap();
    assert!(store.cloud_notes(Some(&repository), Sharing::Shared).unwrap().is_none());
}

#[test]
fn a_cloud_session_cannot_save_notes() {
    let tmp = tempfile::tempdir().unwrap();
    let store = laptop(tmp.path());
    let saved = store.remember(Scope::Shared, agent(), "Keep this").unwrap();
    let machine = Store::new(tmp.path().join("machine"));
    machine
        .install_copy(&store.cloud_notes(None, Sharing::Shared).unwrap().unwrap())
        .unwrap();
    let cloud = cloud_session(machine.root(), tmp.path());

    let id = saved.id.to_string();
    for (tool, args) in [
        ("remember", json!({"text": "New fact"})),
        ("remember", json!({"text": "New fact", "scope": "repository"})),
        ("edit", json!({"id": id, "text": "Changed"})),
        ("forget", json!({"id": id})),
    ] {
        assert_eq!(cloud.call(tool, &args), Err(tools::CLOUD_REFUSAL.to_string()), "{tool}");
    }
    // The store refuses too, whoever asks.
    let refused = machine.remember(Scope::Shared, agent(), "Direct").unwrap_err();
    assert_eq!(refused.to_string(), tools::CLOUD_REFUSAL);
    assert!(machine.forget(None, Sharing::Shared, saved.id).is_err());
    let left = machine.entries(None).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].text, "Keep this");
}

/// The person's app writes a cloud session's note to the person's own store, with a local session's checks, and the
/// fresh copy it sends shows the note on the machine.
#[test]
fn a_cloud_write_reaches_the_persons_store_and_the_fresh_copy() {
    let tmp = tempfile::tempdir().unwrap();
    let store = laptop(tmp.path());
    let (clone, repository) = checkout(tmp.path(), "app", "https://github.com/acme/app");
    let hosted = Repository::from_url("https://github.com/acme/app").unwrap();
    assert_eq!(hosted, repository);
    let machine = Store::new(tmp.path().join("machine"));
    let write = |sharing| {
        tools::Session::for_cloud_write(
            store.clone(),
            Some(hosted.clone()),
            "claude".into(),
            "t1".into(),
            sharing,
        )
        .expect("memory is on")
    };

    let saved = write(Sharing::Shared)
        .call("remember", &json!({"text": "Run the API tests with --locked"}))
        .unwrap();
    assert_eq!(saved["saved"], "Saved for all your projects.");
    let kept = write(Sharing::Repository)
        .call("remember", &json!({"text": "Staging needs a VPN"}))
        .unwrap();
    assert_eq!(kept["saved"], "Saved for acme/app.");
    // The project's choice and the personal scope refuse as they do here.
    assert!(
        write(Sharing::Repository)
            .call("remember", &json!({"text": "x", "scope": "shared"}))
            .is_err()
    );
    assert_eq!(
        write(Sharing::Shared).call("remember", &json!({"text": "x", "scope": "personal"})),
        Err(tools::PERSONAL_REFUSAL.into())
    );
    assert_eq!(
        write(Sharing::Off).call("remember", &json!({"text": "x"})),
        Err(tools::PROJECT_OFF.into())
    );

    machine
        .install_copy(&store.cloud_notes(Some(&hosted), Sharing::Shared).unwrap().unwrap())
        .unwrap();
    // The machine's session runs in its clone of the repository.
    let cloud = cloud_session(machine.root(), &clone);
    let mut found = texts(&cloud.call("recall", &json!({})).unwrap());
    found.sort();
    assert_eq!(found, ["Run the API tests with --locked", "Staging needs a VPN"]);

    // Edit and forget change the person's store too.
    let id = kept["id"].as_str().unwrap();
    write(Sharing::Shared)
        .call("edit", &json!({"id": id, "text": "Staging needs the VPN on"}))
        .unwrap();
    write(Sharing::Shared)
        .call("forget", &json!({"id": saved["id"]}))
        .unwrap();
    let left: Vec<String> = store
        .entries(Some(&hosted))
        .unwrap()
        .into_iter()
        .map(|entry| entry.text)
        .collect();
    assert!(left.contains(&"Staging needs the VPN on".to_string()), "{left:?}");
    assert!(
        !left.contains(&"Run the API tests with --locked".to_string()),
        "{left:?}"
    );

    // Memory off on the person's computer, or a store that is itself a copy: no write.
    assert!(
        tools::Session::for_cloud_write(machine.clone(), None, "claude".into(), "t1".into(), Sharing::Shared).is_none()
    );
    store.set_enabled(false).unwrap();
    assert!(
        tools::Session::for_cloud_write(store.clone(), None, "claude".into(), "t1".into(), Sharing::Shared).is_none()
    );
}

#[test]
fn recall_before_the_copy_arrives_says_so_then_reads_it() {
    let tmp = tempfile::tempdir().unwrap();
    let store = laptop(tmp.path());
    store.remember(Scope::Shared, agent(), "Arrives later").unwrap();
    let machine = Store::new(tmp.path().join("machine"));
    // Gateway started the agent before the app reached the machine.
    let cloud = cloud_session(machine.root(), tmp.path());
    assert_eq!(cloud.call("recall", &json!({})), Err(tools::NO_COPY.to_string()));

    machine
        .install_copy(&store.cloud_notes(None, Sharing::Shared).unwrap().unwrap())
        .unwrap();
    assert_eq!(texts(&cloud.call("recall", &json!({})).unwrap()), ["Arrives later"]);
}

#[test]
fn the_copy_is_bounded_and_says_what_it_left_out() {
    let tmp = tempfile::tempdir().unwrap();
    let store = laptop(tmp.path());
    let (clone, repository) = checkout(tmp.path(), "app", "https://github.com/acme/app");
    for n in 0..COPY_NOTES + 20 {
        store.remember(Scope::Shared, agent(), &format!("Shared {n}")).unwrap();
    }
    store
        .remember(Scope::Shared, agent(), &"x".repeat(COPY_BYTES + 1))
        .unwrap();
    store
        .remember(repository.scope(), agent(), "Oldest repository fact")
        .unwrap();

    let copy = store.cloud_notes(Some(&repository), Sharing::Shared).unwrap().unwrap();
    assert_eq!(copy.notes.len(), COPY_NOTES);
    assert_eq!(copy.left_out, 22);
    assert!(copy.notes.iter().map(|note| note.text.len()).sum::<usize>() <= COPY_BYTES);
    // The repository's note first, then the newest shared ones.
    assert_eq!(copy.notes[0].text, "Oldest repository fact");
    assert_eq!(copy.notes[1].text, format!("Shared {}", COPY_NOTES + 19));
    assert!(!copy.notes.iter().any(|note| note.text == "Shared 0"));

    let machine = Store::new(tmp.path().join("machine"));
    machine.install_copy(&copy).unwrap();
    assert_eq!(machine.copy_mark(), Some(CopyMark { left_out: 22 }));
    let cloud = cloud_session(machine.root(), &clone);
    let listed = cloud.call("recall", &json!({})).unwrap();
    assert_eq!(listed["leftOut"], 22);
    assert_eq!(listed["notes"].as_array().unwrap().len(), COPY_NOTES);
    let found = cloud.call("recall", &json!({"query": "shared"})).unwrap();
    assert_eq!(found["leftOut"], 22);
    assert!(
        machine
            .launch_guidance("nexus", false)
            .contains("left out 22 older notes")
    );
}

#[test]
fn session_recognizes_an_installed_copy_without_the_copy_environment() {
    let tmp = tempfile::tempdir().unwrap();
    let local = laptop(tmp.path());
    local.remember(Scope::Shared, Source::Person, "A local note.").unwrap();
    let machine = Store::new(tmp.path().join("machine"));
    machine
        .install_copy(&local.cloud_notes(None, Sharing::Shared).unwrap().unwrap())
        .unwrap();
    let session = tools::Session::with_store(machine, tmp.path(), None, None, Some("shared")).unwrap();
    let startup = session
        .store
        .launch_instructions(tmp.path(), session.sharing, "nexus", tools::ToolNames::Native, false)
        .unwrap();
    assert!(startup.contains("read-only copy"));
    assert!(startup.contains("Use `recall`"));
    assert!(!startup.contains("MCP server"));
    // Native tools have no link to the person's app: they say writes refuse.
    assert!(startup.contains("This session can't save notes"), "{startup}");
    assert_eq!(
        session.call("remember", &json!({"text": "Another note."})),
        Err(tools::CLOUD_REFUSAL.into())
    );
    assert_eq!(session.call("recall", &json!({"query": "local"})).unwrap()["total"], 1);
}

#[test]
fn startup_instructions_on_a_copy_show_the_notes_and_say_they_are_read_only() {
    let tmp = tempfile::tempdir().unwrap();
    let store = laptop(tmp.path());
    let (_, repository) = checkout(&tmp.path().join("laptop"), "app", "https://github.com/acme/app");
    store
        .remember(repository.scope(), agent(), "Use the staging fixtures")
        .unwrap();
    let machine = Store::new(tmp.path().join("machine"));
    machine
        .install_copy(&store.cloud_notes(Some(&repository), Sharing::Shared).unwrap().unwrap())
        .unwrap();
    let (clone, _) = checkout(&tmp.path().join("machine"), "app", "https://github.com/acme/app");

    let guidance = machine.launch_guidance("nexus", true);
    assert!(guidance.contains("through their Nexus app"), "{guidance}");
    assert!(guidance.contains("at the next connect"), "{guidance}");
    assert!(guidance.contains("select:mcp__nexus__recall"), "{guidance}");
    assert!(guidance.contains("select:mcp__nexus__remember"), "{guidance}");
    let startup = machine
        .instructions_for(&clone, Some(&guidance), Sharing::Shared)
        .unwrap();
    assert!(startup.contains("Use the staging fixtures"), "{startup}");
    assert!(startup.contains("[repo]"), "{startup}");
    // A local store keeps the local guidance.
    assert_eq!(
        store.launch_guidance("nexus", true),
        tools::launch_guidance("nexus", true)
    );
}

#[test]
fn an_empty_copy_removes_the_notes() {
    let tmp = tempfile::tempdir().unwrap();
    let store = laptop(tmp.path());
    store.remember(Scope::Shared, agent(), "Gone soon").unwrap();
    let machine = Store::new(tmp.path().join("machine"));
    machine
        .install_copy(&store.cloud_notes(None, Sharing::Shared).unwrap().unwrap())
        .unwrap();
    machine.install_copy(&CloudNotes::default()).unwrap();
    assert!(!machine.enabled().unwrap());
    assert_eq!(machine.copy_mark(), None);
    assert!(!machine.root().join("shared").exists());
    // Removing a copy that is not there creates nothing.
    let never = Store::new(tmp.path().join("never"));
    never.remove_copy().unwrap();
    assert!(!never.root().exists());
}

#[test]
fn a_fresh_copy_drops_the_startup_prompts_of_the_old_one() {
    let tmp = tempfile::tempdir().unwrap();
    let store = laptop(tmp.path());
    let note = store.remember(Scope::Shared, agent(), "Deleted later").unwrap();
    let machine = Store::new(tmp.path().join("machine"));
    machine
        .install_copy(&store.cloud_notes(None, Sharing::Shared).unwrap().unwrap())
        .unwrap();
    let prompt = machine.prompt_file("Notes: Deleted later").unwrap();

    store.forget(None, Sharing::Shared, note.id).unwrap();
    store.remember(Scope::Shared, agent(), "Still here").unwrap();
    machine
        .install_copy(&store.cloud_notes(None, Sharing::Shared).unwrap().unwrap())
        .unwrap();
    assert!(!prompt.exists(), "the old copy's prompt is gone");
}

#[test]
fn an_imported_note_goes_without_this_computers_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let store = laptop(tmp.path());
    let (_, repository) = checkout(tmp.path(), "app", "https://github.com/acme/app");
    let imported = Source::Native {
        agent: "claude".into(),
        profile: "/Users/someone/.claude".into(),
        file: "/Users/someone/.claude/projects/app/memory/build.md".into(),
    };
    store.remember(repository.scope(), imported, "Build with make").unwrap();
    let copy = store.cloud_notes(Some(&repository), Sharing::Shared).unwrap().unwrap();
    let sent = serde_json::to_string(&copy).unwrap();
    assert!(!sent.contains("/Users/someone"), "{sent}");
    assert!(matches!(&copy.notes[0].source, Source::Native { file, .. } if file == "build.md"));
}

#[test]
fn a_hosted_remote_names_the_repository_and_a_local_path_does_not() {
    let key = |url: &str| Repository::from_url(url).map(|repository| repository.key().to_string());
    for url in [
        "https://github.com/Acme/App",
        "https://github.com/acme/app.git",
        "git@github.com:acme/app.git",
    ] {
        assert_eq!(key(url).as_deref(), Some("remote:github.com/acme/app"), "{url}");
    }
    for url in ["", "/srv/git/app", "file:///srv/git/app", "acme/app"] {
        assert_eq!(key(url), None, "{url}");
    }
}
