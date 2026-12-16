use super::*;
use nexus_agent_memory::Scope;

const API: &str = "https://github.com/acme/api";

fn project(id: &str, remote: Option<&str>) -> Project {
    serde_json::from_value(json!({
        "id": id, "name": id, "path": format!("/srv/{id}"), "branch": null, "addedAt": 1,
        "remotes": remote.into_iter().collect::<Vec<_>>(),
    }))
    .expect("a project")
}

fn session(id: &str, project: &str, updated: i64) -> ThreadSummary {
    serde_json::from_value(json!({
        "id": id, "projectId": project, "title": "", "agent": "claude", "model": null,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [],
        "contextTokens": null, "contextWindow": null, "createdAt": 1, "updatedAt": updated, "archived": false
    }))
    .expect("a summary")
}

fn api() -> Repository {
    Repository::from_url(API).expect("a hosted repository")
}

#[test]
fn a_sessions_repository_is_its_projects_hosted_remote() {
    let projects = [project("p1", Some(API)), project("p2", None)];
    assert_eq!(repository_of(&projects, &session("t1", "p1", 1)), Some(api()));
    assert_eq!(repository_of(&projects, &session("t2", "p2", 1)), None);
    assert_eq!(repository_of(&projects, &session("t3", "gone", 1)), None);

    // The machine's copy follows its newest session, else its first project with a hosted remote.
    let web = "https://github.com/acme/web";
    let projects = [project("p1", Some(API)), project("p2", Some(web))];
    let threads = [session("t1", "p1", 1), session("t2", "p2", 5)];
    assert_eq!(machine_repository(&projects, &threads), Repository::from_url(web));
    assert_eq!(machine_repository(&projects, &[]), Some(api()));
    assert_eq!(machine_repository(&[], &threads), None);
}

#[test]
fn the_memory_choice_is_this_computers_project_on_the_repository() {
    let here = [
        project("mine", Some("git@github.com:acme/api.git")),
        project("other", None),
    ];
    let read = |sharing: Result<Sharing, String>| {
        move |id: &str| {
            assert_eq!(id, "mine");
            sharing.clone()
        }
    };
    for sharing in [Sharing::Off, Sharing::Repository, Sharing::Shared] {
        assert_eq!(sharing_for(&here, Some(&api()), read(Ok(sharing))), sharing);
    }
    // A choice that can't be read keeps the notes to the repository, as a launch here does.
    assert_eq!(
        sharing_for(&here, Some(&api()), read(Err("locked".into()))),
        Sharing::Repository
    );
    // No project here on it, or no repository: shared, as a new project.
    let web = Repository::from_url("https://github.com/acme/web");
    assert_eq!(
        sharing_for(&here, web.as_ref(), read(Ok(Sharing::Off))),
        Sharing::Shared
    );
    assert_eq!(sharing_for(&here, None, read(Ok(Sharing::Off))), Sharing::Shared);
}

#[test]
fn a_cloud_write_goes_to_the_persons_store_and_the_fresh_copy_has_it() {
    let tmp = tempfile::tempdir().expect("a folder");
    let store = Store::new(tmp.path().join("memory"));
    let cloud = |sharing, name: &str, arguments: Value| {
        write(store.clone(), Some(api()), sharing, ("claude", "t1"), name, &arguments)
    };
    // Memory off here: nothing is saved, and the agent hears why.
    assert_eq!(
        cloud(Sharing::Shared, "remember", json!({"text": "x"})),
        Err(MEMORY_OFF.into())
    );
    store.set_enabled(true).expect("memory on");
    store
        .remember(Scope::Personal, nexus_agent_memory::Source::Person, "Mine")
        .expect("a note");

    let saved = cloud(
        Sharing::Repository,
        "remember",
        json!({"text": "Use the staging fixtures"}),
    )
    .expect("saved");
    assert_eq!(saved["saved"], "Saved for acme/api.");
    assert!(cloud(Sharing::Off, "remember", json!({"text": "x"})).is_err());
    assert!(
        cloud(Sharing::Shared, "recall", json!({})).is_err(),
        "only writes come here"
    );

    let fresh = copy(&store, Some(&api()), Sharing::Shared);
    let texts: Vec<&str> = fresh.notes.iter().map(|note| note.text.as_str()).collect();
    assert_eq!(texts, ["Use the staging fixtures"], "personal notes stay here");

    let id = saved["id"].as_str().expect("an id");
    cloud(Sharing::Shared, "forget", json!({"id": id})).expect("forgotten");
    // No note left to send: an empty copy, which removes the machine's.
    assert!(copy(&store, Some(&api()), Sharing::Shared).notes.is_empty());
}

#[test]
fn the_answer_is_the_tools_result_for_the_call() {
    let ok = answered(&json!({"id": 4}), Ok(json!({"deleted": true})));
    assert_eq!(ok["id"], 4);
    assert_ne!(ok["result"]["isError"], true);
    let refused = answered(&json!({"id": 5}), Err(MEMORY_OFF.into()));
    assert_eq!(refused["result"]["isError"], true);
    let text = refused["result"]["content"][0]["text"].as_str().unwrap_or_default();
    assert!(text.contains("The note was not saved"), "{text}");
}
