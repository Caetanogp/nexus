use super::*;

fn session(id: &str, parent: Option<&str>) -> CodeSession {
    let mut session = crate::test_session::session(id);
    session.parent = parent.map(str::to_string);
    session
}

fn project(id: &str) -> CodeProject {
    CodeProject {
        id: id.into(),
        name: id.into(),
        branch: Some("main".into()),
        pinned: false,
        remotes: vec![],
        machine: None,
        added_at: 0,
        empty_workspace: false,
        sessions: vec![],
    }
}

fn ids(sessions: &[&CodeSession]) -> Vec<String> {
    sessions.iter().map(|session| session.id.clone()).collect()
}

#[test]
fn a_session_in_a_section_leaves_its_project_and_shows_only_there() {
    let (gateway, desktop) = (project("gateway"), project("desktop"));
    let (a, b, c) = (session("a", None), session("b", None), session("c", None));
    let mut groups = Groups::default();
    let week = groups.add_section("Release week", 1);
    let empty = groups.add_section("Empty", 2);
    groups.file_in_section("a", Some(&week));
    groups.file_in_section("c", Some(&week));
    let (filed, rest) = split(&groups, vec![(&gateway, vec![&a, &b]), (&desktop, vec![&c])]);
    // Sections cross projects; an empty one still shows.
    assert_eq!(filed.len(), 2);
    assert_eq!(filed[0].section.id, week);
    assert_eq!(ids(&filed[0].sessions), ["a", "c"]);
    assert_eq!(filed[1].section.id, empty);
    assert!(filed[1].sessions.is_empty());
    // The projects keep the rest, and so count only them; a project left empty stays listed.
    assert_eq!(rest.len(), 2);
    assert_eq!(ids(&rest[0].1), ["b"]);
    assert!(rest[1].1.is_empty());
}

#[test]
fn with_no_sections_nothing_moves() {
    let gateway = project("gateway");
    let a = session("a", None);
    let mut groups = Groups::default();
    // A session filed in a section that is gone is in its project.
    groups.file_in_section("a", Some("gone"));
    let (filed, rest) = split(&groups, vec![(&gateway, vec![&a])]);
    assert!(filed.is_empty());
    assert_eq!(ids(&rest[0].1), ["a"]);
}

#[test]
fn a_session_with_no_folder_goes_to_the_default_section_unless_moved() {
    let gateway = project("gateway");
    let mut empty = project("empty");
    empty.empty_workspace = true;
    let (a, loose, moved) = (session("a", None), session("loose", None), session("moved", None));
    let mut groups = Groups::default();
    let week = groups.add_section("Release week", 1);
    groups.ensure_default_section("General");
    groups.file_in_section("moved", Some(&week));
    let (filed, rest) = split(&groups, vec![(&gateway, vec![&a]), (&empty, vec![&loose, &moved])]);
    assert_eq!(filed[0].section.id, week);
    assert_eq!(ids(&filed[0].sessions), ["moved"], "the person's own section wins");
    assert_eq!(filed[1].section.id, crate::project_groups::DEFAULT_SECTION);
    assert_eq!(ids(&filed[1].sessions), ["loose"]);
    // The empty workspace is no project.
    assert_eq!(rest.len(), 1);
    assert_eq!(rest[0].0.id, "gateway");
}

#[test]
fn a_linked_session_goes_where_its_family_goes() {
    let gateway = project("gateway");
    let (lead, child, grandchild, orphan) = (
        session("lead", None),
        session("child", Some("lead")),
        session("grandchild", Some("child")),
        session("orphan", Some("archived")),
    );
    let mut groups = Groups::default();
    let week = groups.add_section("Release week", 1);
    groups.file_in_section("lead", Some(&week));
    // Its own filing does not split it from its family.
    groups.file_in_section("grandchild", None);
    let (filed, rest) = split(&groups, vec![(&gateway, vec![&lead, &child, &grandchild, &orphan])]);
    assert_eq!(ids(&filed[0].sessions), ["lead", "child", "grandchild"]);
    // A child whose parent is not listed is drawn on its own, in its project.
    assert_eq!(ids(&rest[0].1), ["orphan"]);
}
