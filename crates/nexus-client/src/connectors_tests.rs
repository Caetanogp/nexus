use serde_json::{Value, json};

use super::*;

#[test]
fn paths_name_each_route_once_and_encode_segments() {
    assert_eq!(CATALOG, "/v1/connectors");
    assert_eq!(connector("google drive"), "/v1/connectors/google%20drive");
    assert_eq!(connect("jira"), "/v1/connections/jira");
    assert_eq!(oauth("microsoft todo"), "/v1/connections/microsoft%20todo/oauth");
    assert_eq!(LINEAR_ISSUES_READ, "/v1/connectors/linear/issues/read");
    assert_eq!(disconnect("jira", "a/1", false), "/v1/connections/jira/a%2F1");
    assert_eq!(disconnect("jira", "a1", true), "/v1/connections/jira/a1?scope=org");
    assert_eq!(availability("jira"), "/v1/policies/connectors/jira");
}

#[test]
fn reads_the_catalog_with_forms_and_access() {
    let catalog: Catalog = read(&json!({ "connectors": [
        {
            "name": "jira",
            "description": "Read-only access to Jira: issues, comments and projects; search with JQL.",
            "operations": [{ "name": "search", "summary": "Search with JQL." }, "not an object"],
            "offered": true,
            "usable": true,
            "connects": ["user", "org", 7],
            "form": {
                "required": ["site", "token"],
                "properties": {
                    "token": { "x-nexus-secret": true },
                    "site": { "description": "Your Jira address", "examples": ["acme.atlassian.net"] },
                    "user_email": "not an object"
                }
            }
        },
        { "name": "notion", "connects": ["user"], "form": null, "oauth": true, "usable": null },
        { "name": "github", "usable": false, "form": "not an object" },
        { "name": "old-thing", "offered": false, "usable": "yes" },
        "not an object"
    ]}));
    assert_eq!(catalog.connectors.len(), 4);
    let jira = &catalog.connectors[0];
    assert_eq!(jira.name.as_deref(), Some("jira"));
    assert_eq!(jira.operations.len(), 1);
    assert_eq!(jira.operations[0].summary.as_deref(), Some("Search with JQL."));
    assert_eq!(jira.offered, Some(true));
    assert_eq!(jira.usable, MemberAccess::Usable);
    assert_eq!(jira.connects, ["user", "org"]);
    let form = jira.form.as_ref().expect("a form");
    assert_eq!(form.required, ["site", "token"]);
    // Gateway's order, not sorted.
    let names: Vec<&str> = form.properties.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["token", "site", "user_email"]);
    assert_eq!(form.properties[0].1.secret, Some(true));
    assert_eq!(form.properties[1].1.example.as_deref(), Some("acme.atlassian.net"));
    assert_eq!(form.properties[2].1, FormField::default());

    let [_, notion, github, old] = &catalog.connectors[..] else {
        panic!("four connectors");
    };
    assert_eq!(
        (notion.usable, notion.form.is_none(), notion.oauth),
        (MemberAccess::Unknown, true, Some(true))
    );
    assert_eq!(
        (github.usable, github.form.is_none()),
        (MemberAccess::Unavailable, true)
    );
    assert_eq!((old.usable, old.offered), (MemberAccess::Unknown, Some(false)));
}

#[test]
fn a_missing_usable_is_usable_and_a_bad_answer_is_empty() {
    let catalog: Catalog = read(&json!({ "connectors": [{ "name": "github" }] }));
    assert_eq!(catalog.connectors[0].usable, MemberAccess::Usable);
    assert_eq!(catalog.connectors[0].offered, None);
    assert!(read::<Catalog>(&json!({ "connectors": "nope" })).connectors.is_empty());
    assert!(read::<Catalog>(&json!([1, 2])).connectors.is_empty());
    assert!(read::<Catalog>(&Value::Null).connectors.is_empty());
}

#[test]
fn reads_connections_detail_and_the_disconnect_answer() {
    let connections: Connections = read(&json!({ "connections": [
        { "connector": "jira", "scope": "org", "account": "a1", "name": "acme", "status": "needs_reconnect",
          "kind": "api_key", "last4": "9f2c", "createdAt": "2026-11-01T09:00:00Z" },
        { "connector": "jira", "scope": "user", "account": "a2", "status": "active", "suspended": true },
        { "connector": "jira", "account": 3 }
    ]}));
    let [first, second, third] = &connections.connections[..] else {
        panic!("three connections");
    };
    assert_eq!(first.status.as_deref(), Some("needs_reconnect"));
    assert_eq!(first.last4.as_deref(), Some("9f2c"));
    assert_eq!(first.created_at.as_deref(), Some("2026-11-01T09:00:00Z"));
    assert_eq!((second.name.as_deref(), second.suspended), (None, Some(true)));
    assert_eq!(third.account, None);

    let detail: Detail = read(&json!({ "name": "linear", "operations": [
        { "name": "comment_create", "summary": "Write (needs a write grant): add a comment", "effect": "mutate" },
        { "name": "issue", "effect": "read" }
    ]}));
    assert_eq!(detail.operations[0].effect.as_deref(), Some("mutate"));
    assert_eq!(detail.operations[1].summary, None);

    let gone: Disconnected = read(&json!({ "disconnected": { "connector": "jira", "account": "a1", "name": "acme" } }));
    assert_eq!(gone.disconnected.and_then(|item| item.name).as_deref(), Some("acme"));
    assert_eq!(
        read::<Disconnected>(&json!({ "disconnected": "acme" })).disconnected,
        None
    );
}

#[test]
fn reads_availability_and_chat_writes() {
    let list: Availabilities = read(&json!({ "connectors": [
        { "name": "jira", "availability": "available", "teams": ["web"], "default": false },
        { "name": "notion", "availability": "enabled_for_all", "teams": null, "default": true }
    ]}));
    assert_eq!(list.connectors[0].teams, ["web"]);
    assert!(list.connectors[1].teams.is_empty());
    assert_eq!(list.connectors[1].default, Some(true));

    let saved: Availability = read(&json!({ "name": "jira", "availability": "disabled", "teams": [] }));
    assert_eq!(saved.availability.as_deref(), Some("disabled"));
    assert_eq!(saved.default, None);

    assert_eq!(
        read::<ChatWrites>(&json!({ "enabled": true, "operations": [] })).enabled,
        Some(true)
    );
    assert_eq!(read::<ChatWrites>(&json!({ "enabled": "yes" })).enabled, None);
    assert_eq!(read::<ChatWrites>(&json!({})).enabled, None);
}

#[test]
fn names_the_persons_repositories_and_their_next_page() {
    assert_eq!(GITHUB_REPOSITORIES, "/v1/connections/github/repositories");
    assert_eq!(github_repositories(None), GITHUB_REPOSITORIES);
    assert_eq!(github_repositories(Some("")), GITHUB_REPOSITORIES);
    assert_eq!(
        github_repositories(Some("a +/%ø")),
        format!("{GITHUB_REPOSITORIES}?cursor=a+%2B%2F%25%C3%B8")
    );
    assert_eq!(
        github_repositories(Some("acct=1&page=2")),
        "/v1/connections/github/repositories?cursor=acct%3D1%26page%3D2"
    );

    let page: GithubRepositories = read(&json!({
        "repositories": [
            { "fullName": "acme/web", "url": "https://github.com/acme/web", "private": true,
              "pushedAt": "2026-11-01T12:00:00Z" },
            { "fullName": "ada/notes", "url": "https://github.com/ada/notes", "private": false, "pushedAt": null },
            { "fullName": 7 },
            "not an object"
        ],
        "nextCursor": "acct=0&page=2"
    }));
    let [web, notes, bad] = &page.repositories[..] else {
        panic!("three repositories");
    };
    assert_eq!(web.full_name.as_deref(), Some("acme/web"));
    assert_eq!(web.private, Some(true));
    assert_eq!(web.pushed_at.as_deref(), Some("2026-11-01T12:00:00Z"));
    assert_eq!((notes.private, notes.pushed_at.as_deref()), (Some(false), None));
    assert_eq!(bad.full_name, None, "a name of the wrong type is absent");
    assert_eq!(page.next_cursor.as_deref(), Some("acct=0&page=2"));

    let last: GithubRepositories = read(&json!({ "repositories": [], "nextCursor": null }));
    assert!(last.repositories.is_empty() && last.next_cursor.is_none());
    assert_eq!(read::<GithubRepositories>(&json!("ok")), GithubRepositories::default());
}
