use super::*;
use crate::project_store::parse_list;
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

fn projects() -> Vec<ProjectSummary> {
    parse_list(&json!({"data": [
        {"id": "web", "name": "Web App", "repos": [{"fullName": "acme/web"}, {"fullName": "acme/shared-ui"}]},
        {"id": "pay", "name": "Payments API", "repos": [{"fullName": "acme/payments"}, {"fullName": "acme/shared-ui"}]},
        {"id": "ops", "name": "Ops", "repos": [{"fullName": "acme/ops"}]}
    ]}))
    .unwrap()
}

fn linked() -> Vec<LinkedRepo> {
    vec![LinkedRepo {
        key: "github:7".into(),
        full_name: "acme/checkout".into(),
        private: true,
    }]
}

#[test]
fn each_local_project_gets_what_will_happen_to_it() {
    let web = folder("web", Some("https://github.com/acme/web"));
    let shared = folder("shared-ui", Some("git@github.com:acme/shared-ui.git"));
    let checkout = folder("checkout", Some("https://github.com/acme/checkout"));
    let dotfiles = folder("dotfiles", Some("https://github.com/alice/dotfiles"));
    let scratch = folder("scratch", None);
    let mut remote = folder("remote-copy", Some("https://github.com/acme/checkout"));
    remote.machine = Some("m1".into());
    let folders = [
        (&web, Some("~/code/web".to_string())),
        (&dotfiles, Some("~/dotfiles".to_string())),
        (&shared, Some("~/code/shared-ui".to_string())),
        (&checkout, None),
        (&scratch, None),
        (&remote, None),
    ];
    let plain = [PlainProject {
        id: "q4".into(),
        name: "Q4 hiring".into(),
        created_ms: 1,
    }];
    let placed = |folder: &CodeProject| folder.id == "web";
    let plan = plan(&folders, &plain, &projects(), &linked(), &placed, &|_| false, "Acme");
    assert_eq!(plan.joined, ["web"]);
    let rows: Vec<(&str, &Outcome)> = plan.rows.iter().map(|row| (row.local.as_str(), &row.outcome)).collect();
    assert_eq!(
        rows,
        [
            (
                "shared-ui",
                &Outcome::Link {
                    choices: vec![("web".into(), "Web App".into()), ("pay".into(), "Payments API".into())]
                }
            ),
            (
                "checkout",
                &Outcome::New {
                    repo: linked()[0].clone()
                }
            ),
            ("dotfiles", &Outcome::Stay("alice/dotfiles isn't linked to Acme".into())),
            ("scratch", &Outcome::Stay("it has no git remote".into())),
            ("q4", &Outcome::Stay("it has no repository".into())),
        ]
    );
    assert_eq!(plan.rows[0].detail, "~/code/shared-ui · acme/shared-ui");
    assert_eq!(plan.rows[4].detail, "Chats only, no folder");
    assert_eq!(plan.movable(), 2);
}

#[test]
fn a_hidden_project_is_never_offered() {
    let ops = folder("ops", Some("https://github.com/acme/ops"));
    let shared = folder("shared-ui", Some("https://github.com/acme/shared-ui"));
    let hidden = |id: &str| id == "ops" || id == "web";
    let plan = plan(
        &[(&ops, None), (&shared, None)],
        &[],
        &projects(),
        &[],
        &|_| false,
        &hidden,
        "Acme",
    );
    assert_eq!(
        plan.rows[0].outcome,
        Outcome::Link {
            choices: vec![("pay".into(), "Payments API".into())]
        }
    );
    assert_eq!(
        plan.rows[1].outcome,
        Outcome::Stay("its project, Ops, is hidden on this computer".into())
    );
}

#[test]
fn nothing_to_import_is_an_empty_plan_with_only_what_stays() {
    let dotfiles = folder("dotfiles", Some("https://github.com/alice/dotfiles"));
    let plan = plan(
        &[(&dotfiles, None)],
        &[],
        &projects(),
        &linked(),
        &|_| false,
        &|_| false,
        "Acme",
    );
    assert_eq!(plan.movable(), 0);
    assert_eq!(plan.rows.len(), 1);
}
