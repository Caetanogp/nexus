use super::*;
use crate::project_store::Kind;

fn project(id: &str) -> ProjectSummary {
    ProjectSummary {
        id: id.into(),
        name: id.to_uppercase(),
        repos: Vec::new(),
        kind: Kind::Company,
        role: Role::Admin,
        setup: None,
    }
}

fn status(code: u16) -> nexus_client::Error {
    nexus_client::error::failed_answer(code, r#"{"error":{"code":"x","message":""}}"#).into()
}

#[test]
fn a_project_left_from_elsewhere_is_said_once() {
    let mut gone = Gone::default();
    gone.left(project("a"), false);
    gone.left(project("a"), false);
    assert_eq!(gone.left.len(), 1);
    assert_eq!(std::mem::take(&mut gone.fresh).len(), 1);
    assert!(gone.fresh.is_empty());
}

#[test]
fn the_person_s_own_delete_needs_no_other_word() {
    let mut gone = Gone::default();
    gone.left(project("mine"), true);
    assert!(gone.fresh.is_empty());
    // A read dropped it before the delete answered: it turns into the person's own.
    gone.left(project("raced"), false);
    gone.left(project("raced"), true);
    assert!(gone.fresh.is_empty());
    assert!(gone.left.iter().all(|left| left.by_me));
}

#[test]
fn a_refusal_says_why_in_one_line() {
    assert_eq!(delete_error(&status(403)), "Only a project admin can delete it.");
    let offline = nexus_client::Error::Transport(nexus_client::Transport::Unreachable("x".into()));
    assert_eq!(delete_error(&offline), "Nexus couldn't reach the Gateway.");
    assert_eq!(delete_error(&status(500)), "The Gateway didn't delete it. Try again.");
}

#[test]
fn a_project_already_gone_counts_as_deleted() {
    assert!(deleted(&Ok(serde_json::json!({}))));
    assert!(deleted(&Err(status(404))));
    assert!(!deleted(&Err(status(403))));
}
