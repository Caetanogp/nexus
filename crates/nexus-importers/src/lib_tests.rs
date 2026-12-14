use std::path::PathBuf;

use super::*;

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

fn places(project: bool) -> Places {
    Places {
        home: fixtures().join("home"),
        project: project.then(|| fixtures().join("project")),
    }
}

fn names(found: &[Found], source: Source) -> Vec<(&'static str, String)> {
    found
        .iter()
        .filter(|row| row.source == source)
        .map(|row| (row.item.kind_label(), row.name.clone()))
        .collect()
}

#[test]
fn finds_each_tools_skills_instructions_and_servers_in_home() {
    let found = scan(&places(false));
    let s = |kind: &'static str, name: &str| (kind, name.to_string());
    assert_eq!(
        names(&found, Source::ClaudeCode),
        vec![
            s("Skill", "pdf-tools"),
            s("Skill", "git-commit"),
            s("Skill", "code-reviewer"),
            s("Instructions", "CLAUDE.md"),
            s("MCP server", "linear"),
            s("MCP server", "github"),
        ]
    );
    assert_eq!(
        names(&found, Source::Cursor),
        vec![s("MCP server", "github"), s("MCP server", "search")]
    );
    assert_eq!(
        names(&found, Source::Codex),
        vec![
            s("Skill", "pr-summary"),
            s("Instructions", "AGENTS.md"),
            s("MCP server", "docs"),
            s("MCP server", "tracker"),
        ]
    );
    assert!(found.iter().all(|row| row.scope == Scope::You));
    assert!(
        found.iter().all(|row| row.origin.starts_with("~/")),
        "the home folder is written ~"
    );
}

#[test]
fn a_project_folder_adds_its_own_rows_and_leaves_the_repos_files_unpicked() {
    let found = scan(&places(true));
    let project: Vec<&Found> = found.iter().filter(|row| row.scope == Scope::Project).collect();
    let picked = |name: &str| {
        project
            .iter()
            .find(|row| row.name == name)
            .unwrap_or_else(|| panic!("{name} found"))
            .picked
    };
    assert!(picked("explain"));
    assert!(!picked("CLAUDE.md"), "agents already read the repository's CLAUDE.md");
    assert!(!picked("AGENTS.md"));
    assert!(picked("style"), "an always-on Cursor rule");
    assert!(!picked("tests"), "a rule for some files only waits for a look");
    assert!(picked(".cursorrules"));
    assert!(picked("db tools"));
    let tests = project.iter().find(|row| row.name == "tests").expect("tests rule");
    assert_eq!(tests.item, Item::Instructions("Name tests after behaviour.".into()));
    assert!(tests.notes[0].contains("**/*.test.ts"));
}

#[test]
fn no_value_from_any_config_reaches_a_row() {
    for row in scan(&places(true)) {
        let text = format!("{row:?}");
        assert!(!text.contains("fixture-not-a-real-value"), "{text}");
    }
}

#[test]
fn every_key_is_unique() {
    let found = scan(&places(true));
    let keys: std::collections::BTreeSet<&str> = found.iter().map(|row| row.key.as_str()).collect();
    assert_eq!(keys.len(), found.len());
}

#[test]
fn an_empty_home_finds_nothing() {
    let found = scan(&Places {
        home: fixtures().join("missing"),
        project: Some(fixtures().join("missing")),
    });
    assert!(found.is_empty());
    assert_eq!(summary(&found, Source::Cursor), "Nothing found");
}

#[test]
fn the_summary_counts_each_kind() {
    let found = scan(&places(false));
    assert_eq!(
        summary(&found, Source::ClaudeCode),
        "3 skills, 1 instructions file, 2 MCP servers"
    );
    assert_eq!(summary(&found, Source::Cursor), "2 MCP servers");
}
