use super::*;

fn projects() -> Vec<ProjectChoice> {
    let project = |id: &str, name: &str, repos: &[&str]| ProjectChoice {
        id: id.into(),
        name: name.into(),
        repos: repos.iter().map(|repo| repo.to_string()).collect(),
    };
    vec![
        project("p1", "Web", &["acme/web", "acme/ui"]),
        project("p2", "API", &["acme/api", "acme/web"]),
        project("p3", "Docs", &["acme/docs"]),
    ]
}

fn listed(offer: &RepoOffer) -> Vec<(&str, &str)> {
    offer
        .repos
        .iter()
        .map(|choice| (choice.repo.as_str(), choice.project.as_str()))
        .collect()
}

#[test]
fn the_projects_it_works_in_give_every_repository_once() {
    let offer = RepoOffer::new(&projects(), &["p1".into(), "p2".into()], true);
    assert_eq!(offer.every, ["acme/web", "acme/ui", "acme/api"]);
    assert_eq!(
        listed(&offer),
        [("acme/web", "Web"), ("acme/ui", "Web"), ("acme/api", "API")],
        "a repository in two projects is listed once, under the first"
    );
}

#[test]
fn no_project_lists_every_project_in_new_bot_and_none_for_a_saved_bot() {
    let new_bot = RepoOffer::new(&projects(), &[], true);
    assert!(new_bot.every.is_empty());
    assert_eq!(new_bot.repos.len(), 4);
    let saved = RepoOffer::new(&projects(), &["gone".into()], false);
    assert_eq!(saved, RepoOffer::default(), "only Every repository it works in");
}
