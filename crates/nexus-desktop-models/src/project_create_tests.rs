use super::*;
use nexus_client::projects;
use serde_json::json;

fn refused(status: u16, code: &str) -> nexus_client::Error {
    let body = json!({"error": {"code": code, "message": format!("{code} said the gateway")}}).to_string();
    nexus_client::error::failed_answer(status, &body).into()
}

fn offline_error() -> nexus_client::Error {
    nexus_client::Error::Transport(nexus_client::Transport::Unreachable("down".into()))
}

fn person(id: &str, admin: bool) -> MemberPick {
    MemberPick {
        who: Candidate {
            subject: Subject::Person,
            id: id.into(),
            name: id.into(),
            detail: String::new(),
            org_admin: admin,
        },
        role: MemberRole::Member,
    }
}

fn repo(id: u64, name: &str) -> LinkedRepo {
    LinkedRepo {
        key: format!("github:{id}"),
        full_name: name.into(),
        private: true,
    }
}

#[test]
fn linked_repositories_give_the_gateway_s_key_by_github_id() {
    let repos = parse_linked(&json!({"repositories": [
        {"id": "bench:910002", "githubId": 910002, "fullName": "acme/web-e2e", "private": true},
        {"id": "bench:910001", "githubId": "910001", "fullName": "acme/web"},
        {"id": "x", "fullName": "acme/no-id"},
        {"id": "bench:910001", "githubId": 910001, "fullName": "acme/web"},
        // The Gateway's own answer: no githubId, the row's id is `<installation>:<github id>`.
        {"id": "bench:910005", "installationId": "bench", "private": true, "fullName": "acme/checkout"}
    ]}));
    assert_eq!(
        repos,
        vec![
            repo(910005, "acme/checkout"),
            LinkedRepo {
                key: "github:910001".into(),
                full_name: "acme/web".into(),
                private: false
            },
            repo(910002, "acme/web-e2e"),
        ]
    );
    assert_eq!(
        linked_for(&repos, "github.com/Acme/Web").map(|repo| repo.key.as_str()),
        Some("github:910001")
    );
    assert_eq!(linked_for(&repos, "gitlab.com/acme/web"), None);
}

#[test]
fn people_and_teams_read_with_names_and_org_admins_marked() {
    let people = parse_people(&json!({"members": [
        {"userId": "u2", "email": "bob@acme.test", "name": "Bob", "role": "admin"},
        {"userId": "u3", "email": "carol@acme.test", "role": "member"},
        {"email": "nobody@acme.test"}
    ]}));
    assert_eq!(people.len(), 2);
    assert_eq!((people[0].name.as_str(), people[0].org_admin), ("Bob", true));
    assert_eq!(
        (people[1].name.as_str(), people[1].org_admin),
        ("carol@acme.test", false)
    );
    let teams = parse_teams(&json!({"teams": [{"id": "t1", "slug": "platform", "name": "Platform", "members": 2}]}));
    assert_eq!(teams[0].subject, Subject::Team);
    assert_eq!(
        (teams[0].name.as_str(), teams[0].detail.as_str()),
        ("Platform", "2 people")
    );
}

#[test]
fn a_create_is_the_project_then_its_repos_then_its_members() {
    let draft = Draft {
        name: " Checkout ".into(),
        owner: Owner::Company,
        repos: vec![repo(1, "acme/checkout")],
        members: vec![person("bob", true), person("carol", false)],
    };
    let made = steps(&draft, false);
    assert_eq!(made.len(), 3, "an org admin needs no row: {made:?}");
    assert_eq!(made[0], Step::Create);
    assert_eq!(made[2], Step::Member(person("carol", false)));
    assert_eq!(
        create_body(&draft.name, Owner::Company, false),
        json!({"name": "Checkout"})
    );
    let body = create_body("Checkout", Owner::Company, false);
    let (verb, path, sent) = step_call(&made[0], None, Some(body.clone())).unwrap();
    assert_eq!((verb, path.as_str(), sent), (Verb::Post, projects::LIST, Some(body)));
    assert_eq!(step_call(&made[1], None, None), None, "a later step needs the project");
    let (verb, path, body) = step_call(&made[1], Some("p 1"), None).unwrap();
    assert_eq!((verb, path, body), (Verb::Put, projects::repo("p 1", "github:1"), None));
    let (_, path, body) = step_call(&made[2], Some("p1"), None).unwrap();
    assert_eq!(path, projects::member("p1", "user", "carol"));
    assert_eq!(body, Some(json!({"role": "member"})));
}

#[test]
fn a_personal_project_takes_no_members() {
    let draft = Draft {
        name: "Spikes".into(),
        owner: Owner::Personal,
        repos: vec![],
        members: vec![person("carol", false)],
    };
    assert_eq!(steps(&draft, false), vec![Step::Create]);
    assert_eq!(
        create_body("Spikes", Owner::Personal, false),
        json!({"name": "Spikes", "ownerKind": "person"})
    );
    // A personal organization's project is its own: no ownerKind, and no members either.
    assert_eq!(create_body("Spikes", Owner::Personal, true), json!({"name": "Spikes"}));
    let company = Draft {
        owner: Owner::Company,
        ..draft
    };
    assert_eq!(steps(&company, true), vec![Step::Create]);
}

#[test]
fn each_refusal_reads_as_a_sentence_about_it() {
    assert_eq!(
        create_error(&refused(409, "project_slug_taken"), Owner::Company, "Acme"),
        "That name is taken in Acme. Try another."
    );
    assert!(name_taken(&refused(409, "project_limit"), "Acme").is_none());
    assert_eq!(
        create_error(&refused(409, "project_limit"), Owner::Company, "Acme"),
        "Acme has as many projects as it can have. An admin archives one to make room."
    );
    assert_eq!(
        create_error(&refused(409, "project_limit"), Owner::Personal, "Acme"),
        "You have as many personal projects as one person can have."
    );
    assert_eq!(
        create_error(&offline_error(), Owner::Company, "Acme"),
        "Nexus couldn't reach the Gateway. Try again."
    );
    assert_eq!(
        create_error(&refused(400, "invalid"), Owner::Company, "Acme"),
        "Invalid said the gateway."
    );
    let lost = Step::Repo(repo(3, "acme/payments"));
    assert_eq!(
        step_error(&refused(409, "repository_not_linked"), &lost, "Acme"),
        "acme/payments isn't linked to Acme any more. An admin links it again in Settings › Repositories."
    );
    assert_eq!(
        step_error(
            &refused(404, "unknown_member"),
            &Step::Member(person("carol", false)),
            "Acme"
        ),
        "carol isn't in Acme any more."
    );
    assert_eq!(
        step_error(&offline_error(), &lost, "Acme"),
        "Nexus couldn't reach the Gateway."
    );
}

#[test]
fn access_comes_from_what_the_person_s_github_lists() {
    use nexus_cloud::desktop::{CloudRepo, RepositoryList};
    let mut seen = RepositoryList {
        repos: vec![CloudRepo {
            name: "Acme/Checkout".into(),
            url: "https://github.com/Acme/Checkout".into(),
            private: true,
            pushed_at: None,
        }],
        complete: true,
    };
    assert_eq!(access("acme/checkout", Some(&seen)), Access::Readable);
    assert_eq!(access("acme/infra-secrets", Some(&seen)), Access::Unreadable);
    assert_eq!(access("acme/web", None), Access::Unknown, "no GitHub sign-in");
    seen.complete = false;
    assert_eq!(access("acme/checkout", Some(&seen)), Access::Readable);
    assert_eq!(access("acme/infra-secrets", Some(&seen)), Access::Unknown);
}

#[test]
fn keys_are_fresh_per_step() {
    assert_ne!(new_key(), new_key());
}
