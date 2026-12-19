use super::*;

// The std attribute by path: the crate's prelude can bring GPUI's own `test` into scope.
#[::core::prelude::v1::test]
fn a_name_is_taken_whatever_its_case_and_spaces() {
    let names = ["CI Doctor", "Nexus"];
    assert!(name_taken(" ci doctor ", names));
    assert!(name_taken("NEXUS", names));
    assert!(!name_taken("CI Doctor 2", names));
    assert!(!name_taken("  ", names), "an empty name is the form's other error");
}

#[::core::prelude::v1::test]
fn the_form_says_its_projects_and_owner_plainly() {
    let projects = ["Web", "API", "Docs"].map(|name| ProjectChoice {
        id: name.to_lowercase(),
        name: name.into(),
        repos: Vec::new(),
    });
    let picked = |ids: &[&str]| -> Vec<String> { ids.iter().map(|id| id.to_string()).collect() };
    assert_eq!(works_in_label(&[], &projects), "Pick projects");
    assert_eq!(works_in_label(&picked(&["web"]), &projects), "Web");
    assert_eq!(works_in_label(&picked(&["web", "api"]), &projects), "Web and API");
    assert_eq!(
        works_in_label(&picked(&["web", "api", "docs"]), &projects),
        "Web and 2 more"
    );
    assert_eq!(
        owner_help("Acme", true, false, "CI Doctor", Some("Ana")),
        "Acts as you, on your plan. Its work says \"CI Doctor, for Ana\"."
    );
    assert_eq!(
        owner_help("Acme", true, false, "", Some("Ana")),
        "Acts as you, on your plan."
    );
    assert_eq!(
        owner_help("Acme", true, true, "CI Doctor", Some("Ana")),
        "Runs on Acme's budget as the GitHub App. Starts with an empty memory."
    );
    assert_eq!(
        owner_help("Acme", false, false, "CI Doctor", None),
        "Acts as you, on your plan. Only Acme admins can make company bots."
    );
}
