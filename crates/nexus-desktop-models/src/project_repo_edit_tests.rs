use super::*;
use crate::project_store::{Kind, Role};

fn linked(id: u64, name: &str) -> LinkedRepo {
    LinkedRepo {
        key: format!("github:{id}"),
        full_name: name.into(),
        private: true,
    }
}

fn project(repos: &[(&str, &str)]) -> ProjectSummary {
    ProjectSummary {
        id: "web".into(),
        name: "Web".into(),
        repos: repos
            .iter()
            .map(|(key, name)| RepoRef {
                key: format!("github.com/{name}").to_lowercase(),
                full_name: name.to_string(),
                repo_key: Some(key.to_string()),
                base_branch: None,
            })
            .collect(),
        kind: Kind::Company,
        role: Role::Admin,
        setup: None,
    }
}

fn status(code: u16) -> nexus_client::Error {
    nexus_client::error::failed_answer(code, r#"{"error":{"code":"x","message":""}}"#).into()
}

#[test]
fn add_offers_only_the_linked_repositories_the_project_lacks() {
    let linked = [linked(1, "acme/web"), linked(2, "acme/api"), linked(3, "Acme/Docs")];
    // One the project has by key, one by name in another case.
    let project = project(&[("github:1", "acme/web"), ("github:9", "acme/docs")]);
    let names: Vec<&str> = addable(&linked, &project)
        .into_iter()
        .map(|repo| repo.full_name.as_str())
        .collect();
    assert_eq!(names, ["acme/api"]);
}

#[test]
fn a_refused_change_names_the_repository_and_why() {
    let adding = RepoChange::Adding("acme/api".into());
    let (line, refused) = change_error(&status(403), &adding, "Web");
    assert_eq!(line, "acme/api wasn't added. You're not an admin of Web any more.");
    assert!(refused);
    let removing = RepoChange::Removing("acme/web".into());
    let (line, refused) = change_error(&status(500), &removing, "Web");
    assert!(line.starts_with("acme/web wasn't removed. "), "{line}");
    assert!(!refused);
}
