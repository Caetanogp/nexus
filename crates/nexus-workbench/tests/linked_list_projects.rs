//! Discovery reports the same project eligibility as a subsession start.

use crate::support;

use nexus_workbench::{Config, Limits, OrchCode, Subsessions};
use serde_json::{Value, json};
use support::cross::*;
use support::*;

#[tokio::test]
async fn lists_open_projects_and_matches_their_start_refusals() {
    let s = setup("list-projects", bounded());
    let other = trusted(&s);
    git(
        std::path::Path::new(&other.path),
        &["remote", "add", "upstream", "https://github.com/acme/upstream"],
    );
    git(
        std::path::Path::new(&other.path),
        &["remote", "add", "origin", "git@github.com:Acme/Elsewhere.git"],
    );
    let untrusted = repo(&s, "Untrusted");
    let archived = repo(&s, "Archived");
    s.workbench
        .update_project(&archived.id, None, Some(true))
        .expect("archive project");
    let lead = root(&s, new_root(&s.project, "Plan the release")).await;
    let listed = s
        .workbench
        .list_projects(&lead.id, None, 50)
        .await
        .expect("list projects");
    assert_eq!(listed["cross_project"], true);
    assert_eq!(listed["message"], Value::Null);
    assert_eq!(listed["total"], 3);
    assert_eq!(listed["truncated"], false);
    let projects = listed["projects"].as_array().expect("projects array");
    assert_eq!(
        projects
            .iter()
            .map(|project| project["id"].as_str().expect("id"))
            .collect::<Vec<_>>(),
        [s.project.as_str(), other.id.as_str(), untrusted.id.as_str()]
    );
    assert_eq!(projects[0]["this_session"], true);
    assert_eq!(projects[0]["can_start"], true);
    assert_eq!(projects[0]["refusal"], Value::Null);
    assert_eq!(projects[1]["github"], "acme/elsewhere");
    assert_eq!(projects[1]["folder"], other.path);
    assert_eq!(projects[1]["this_session"], false);
    assert_eq!(projects[1]["trusted"], true);
    assert_eq!(projects[1]["can_start"], true);
    assert_eq!(projects[2]["trusted"], false);
    assert_eq!(projects[2]["can_start"], false);
    assert_eq!(projects[2]["refusal"]["code"], "project_untrusted");
    for project in projects {
        let start = into(project["start_with"].as_str().expect("selector"), "Build it");
        if project["can_start"] == true {
            let child = finished_child(&s, &lead.id, start).await;
            assert_eq!(project["id"], child.project_id);
        } else {
            let (code, message) = refused(&s, &lead.id, start).await;
            assert_eq!(project["refusal"], json!({"code": code, "message": message}));
        }
    }

    let limited = s
        .workbench
        .list_projects(&lead.id, None, 1)
        .await
        .expect("bounded list");
    assert_eq!(limited["total"], 3);
    assert_eq!(limited["truncated"], true);
    assert_eq!(limited["projects"], json!([projects[0]]));
    let filtered = s
        .workbench
        .list_projects(&lead.id, Some("  ACME/ELSE  "), 1)
        .await
        .expect("filtered list");
    assert_eq!(filtered["total"], 1);
    assert_eq!(filtered["truncated"], false);
    assert_eq!(filtered["projects"], json!([projects[1]]));
    done(s).await;
}

#[tokio::test]
async fn turning_cross_project_off_only_lists_the_callers_project() {
    let s = setup_with("list-projects-off", bounded(), true, |config| Config {
        cross_project_on: false,
        ..config
    });
    let lead = root(&s, new_root(&s.project, "Plan the release")).await;
    let other = trusted(&s);
    let (code, message) = refused(&s, &lead.id, into(&other.id, "Build it")).await;
    assert_eq!(code, OrchCode::CrossProjectOff);

    let listed = s
        .workbench
        .list_projects(&lead.id, None, 50)
        .await
        .expect("list projects");
    assert_eq!(listed["cross_project"], false);
    assert_eq!(listed["message"], message);
    assert_eq!(listed["total"], 1);
    assert_eq!(listed["projects"][0]["id"], s.project);
    assert_eq!(listed["projects"][0]["can_start"], true);
    let hidden = s
        .workbench
        .list_projects(&lead.id, Some(&other.name), 50)
        .await
        .expect("filtered list");
    assert_eq!(hidden["projects"], json!([]));
    assert_eq!(hidden["total"], 0);

    s.workbench
        .update_project(&s.project, None, Some(true))
        .expect("archive the caller's project");
    let listed = s
        .workbench
        .list_projects(&lead.id, None, 50)
        .await
        .expect("list projects");
    assert_eq!(listed["projects"], json!([]));
    let own = finished_child(&s, &lead.id, child(lead.agent, "Build it")).await;
    assert_eq!(own.project_id, s.project);
    done(s).await;
}

#[tokio::test]
async fn a_child_outside_the_root_checks_its_own_project_too() {
    let s = setup(
        "list-projects-child",
        Limits {
            max_depth: Some(2),
            ..bounded()
        },
    );
    let other = trusted(&s);
    let lead = root(&s, new_root(&s.project, "Plan the release")).await;
    let child = finished_child(&s, &lead.id, into(&other.id, "Build it")).await;

    s.workbench.set_claude_trust(&other.id, false).expect("revoke trust");
    let listed = s
        .workbench
        .list_projects(&child.id, None, 50)
        .await
        .expect("list projects");
    let own = &listed["projects"][0];
    assert_eq!(own["id"], other.id);
    assert_eq!(own["this_session"], true);
    assert_eq!(own["can_start"], false);
    let start = into(own["start_with"].as_str().expect("selector"), "Check it");
    let (code, message) = refused(&s, &child.id, start.clone()).await;
    assert_eq!(code, OrchCode::ProjectUntrusted);
    assert_eq!(own["refusal"], json!({"code": code, "message": message}));
    assert!(message.contains("You chose Don't trust"), "{message}");

    s.workbench.set_claude_trust(&other.id, true).expect("trust again");
    s.workbench.set_subsessions(Subsessions {
        cross_project_on: false,
        ..Subsessions::default()
    });
    let listed = s
        .workbench
        .list_projects(&child.id, None, 50)
        .await
        .expect("list projects");
    assert_eq!(listed["total"], 1);
    assert_eq!(listed["projects"][0]["id"], other.id);
    let (code, message) = refused(&s, &child.id, start).await;
    assert_eq!(code, OrchCode::CrossProjectOff);
    assert_eq!(
        listed["projects"][0]["refusal"],
        json!({"code": code, "message": message})
    );
    done(s).await;
}
