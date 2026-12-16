use super::*;
use serde_json::json;

fn folder(id: &str, remote: Option<&str>) -> CodeProject {
    CodeProject {
        id: id.into(),
        name: id.into(),
        branch: None,
        pinned: false,
        remotes: remote.map(String::from).into_iter().collect(),
        sessions: Vec::new(),
        machine: None,
        added_at: 0,
        empty_workspace: false,
    }
}

fn listed(projects: Value) -> Vec<ProjectSummary> {
    parse_list(&json!({ "data": projects })).unwrap()
}

fn seeded() -> Vec<ProjectSummary> {
    listed(json!([
        {"id": "web", "name": "Web App", "role": "admin", "ownerKind": "org",
         "repos": [{"repoKey": "github:1", "fullName": "acme/web"}, {"repoKey": "github:2", "fullName": "acme/web-e2e"}]},
        {"id": "pay", "name": "Payments API", "role": "member", "ownerKind": "person",
         "repos": [{"repoKey": "github:3", "fullName": "Acme/Payments"}]},
        {"id": "old", "name": "Old", "archivedAt": "2026-11-01T00:00:00Z", "repos": []}
    ]))
}

#[test]
fn the_gateway_list_gives_summaries_without_archived_projects() {
    let projects = seeded();
    assert_eq!(projects.len(), 2);
    assert_eq!(projects[0].name, "Web App");
    assert_eq!((projects[0].kind, projects[0].role), (Kind::Company, Role::Admin));
    assert_eq!((projects[1].kind, projects[1].role), (Kind::Personal, Role::Member));
    assert_eq!(projects[1].repos[0].key, "github.com/acme/payments");
    assert_eq!(projects[0].setup, None);
    assert!(parse_list(&json!({"nope": []})).is_err());
}

#[test]
fn https_ssh_case_and_dot_git_remotes_give_one_key() {
    for remote in [
        "https://github.com/acme/web",
        "https://github.com/acme/web.git",
        "https://GitHub.com/Acme/Web.git/",
        "git@github.com:acme/web.git",
        "ssh://git@github.com/acme/web.git",
        "https://www.github.com/acme/web",
    ] {
        assert_eq!(repo_key(remote).as_deref(), Some("github.com/acme/web"), "{remote}");
    }
    assert_eq!(repo_key("/home/me/web"), None);
}

#[test]
fn a_folder_here_joins_no_project_by_its_remote_alone() {
    // A new project that lists acme/web must not take the sessions of every folder that has acme/web.
    let projects = seeded();
    let local = [
        folder("l-web", Some("git@github.com:acme/web.git")),
        folder("l-pay", Some("https://github.com/acme/payments")),
        folder("l-notes", Some("https://github.com/me/notes")),
        folder("l-plain", None),
    ];
    assert!(auto_links(&projects, &local, &no_picks).is_empty());
    for folder in &local {
        assert!(folder_owner(&projects, folder, &no_picks).is_none(), "{}", folder.id);
    }
    let picked = |local: &str| (local == "l-web").then(|| "web".to_string());
    assert_eq!(
        auto_links(&projects, &local, &picked),
        [AutoLink {
            gateway_project_id: "web".into(),
            repo_key: "github.com/acme/web".into(),
            local_project_id: "l-web".into(),
            manual: true,
        }]
    );
}

#[test]
fn a_copy_on_another_machine_goes_by_its_repository() {
    let mut server = folder("server", Some("https://github.com/acme/web"));
    server.machine = Some("m1".into());
    let projects = seeded();
    let (owner, manual) = folder_owner(&projects, &server, &no_picks).unwrap();
    assert_eq!((owner.id.as_str(), manual), ("web", false));
}

fn no_picks(_: &str) -> Option<String> {
    None
}

#[test]
fn a_repository_in_two_projects_links_to_neither() {
    let projects = listed(json!([
        {"id": "a", "name": "A", "repos": [{"fullName": "acme/web"}]},
        {"id": "b", "name": "B", "repos": [{"fullName": "acme/web"}]}
    ]));
    assert!(owner_of(&projects, "github.com/acme/web").is_none());
    assert!(
        auto_links(
            &projects,
            &[folder("l", Some("https://github.com/acme/web"))],
            &no_picks
        )
        .is_empty()
    );
}

#[test]
fn a_folder_the_person_put_in_a_project_links_there_while_it_is_listed() {
    let projects = listed(json!([
        {"id": "a", "name": "A", "repos": [{"fullName": "acme/web"}]},
        {"id": "b", "name": "B", "repos": [{"fullName": "acme/web"}]}
    ]));
    let local = [folder("l", Some("https://github.com/acme/web"))];
    let picked = |local: &str| (local == "l").then(|| "b".to_string());
    let links = auto_links(&projects, &local, &picked);
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].gateway_project_id, "b");
    assert!(links[0].manual);
    // A pick of a project no longer listed links nowhere.
    let gone = |_: &str| Some("gone".to_string());
    assert!(auto_links(&projects, &local, &gone).is_empty());
}

#[test]
fn a_copy_on_another_machine_is_not_a_folder_here() {
    let mut cloud = folder("cloud", Some("https://github.com/acme/web"));
    cloud.machine = Some("m1".into());
    assert!(auto_links(&seeded(), &[cloud], &no_picks).is_empty());
}

#[test]
fn local_mode_gives_the_same_shape() {
    let plain = [PlainProject {
        id: "q4".into(),
        name: "Q4 hiring".into(),
        created_ms: 1,
    }];
    let summaries = local_summaries(&[folder("l-web", Some("git@github.com:acme/web.git"))], &plain);
    assert_eq!(summaries.len(), 2);
    assert_eq!(summaries[0].repos[0].key, "github.com/acme/web");
    assert_eq!(summaries[0].repos[0].full_name, "acme/web");
    assert_eq!((summaries[1].name.as_str(), summaries[1].repos.len()), ("Q4 hiring", 0));
}

#[test]
fn a_refused_rename_says_why() {
    let core = |status: u16, message: &str| -> nexus_client::Error {
        nexus_client::error::failed_answer(status, &json!({"error": {"code": "x", "message": message}}).to_string())
            .into()
    };
    assert_eq!(
        rename_error(&core(409, "taken"), "Payments", "Acme"),
        "Couldn't rename to Payments. That name is taken in Acme."
    );
    assert_eq!(
        rename_error(&core(403, "no"), "Payments", "Acme"),
        "Couldn't rename to Payments. Only a project admin can rename it."
    );
    assert_eq!(
        rename_error(&core(400, "a project's name is 1 to 80 characters"), "Web", "Acme"),
        "Couldn't rename to Web. A project's name is 1 to 80 characters."
    );
    let offline = nexus_client::Error::Transport(nexus_client::Transport::Unreachable("refused".into()));
    assert!(super::offline(&offline));
    assert_eq!(
        rename_error(&offline, "Payments", "Acme"),
        "Couldn't rename to Payments. Nexus couldn't reach the Gateway."
    );
    assert!(!super::offline(&core(500, "boom")));
}

#[test]
fn a_snapshot_is_kept_per_account() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("projects-snapshots.json");
    assert_eq!(load_snapshot_at(&file, "a"), None);
    save_snapshot_at(&file, "a", &json!({"data": [1]}), 10).unwrap();
    save_snapshot_at(&file, "b", &json!({"data": [2]}), 20).unwrap();
    save_snapshot_at(&file, "a", &json!({"data": [3]}), 30).unwrap();
    assert_eq!(load_snapshot_at(&file, "a"), Some((json!({"data": [3]}), 30)));
    assert_eq!(load_snapshot_at(&file, "b"), Some((json!({"data": [2]}), 20)));
    std::fs::write(&file, b"{broken").unwrap();
    assert_eq!(load_snapshot_at(&file, "a"), None, "a broken file reads as none");
}

#[test]
fn the_offline_line_names_the_time_it_was_read() {
    let line = offline_line(0);
    assert!(line.starts_with("Offline · Last updated "), "{line}");
    assert_eq!(line.len(), "Offline · Last updated 00:00".len());
}
