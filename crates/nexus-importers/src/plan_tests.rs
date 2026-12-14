use std::collections::BTreeSet;

use super::*;
use crate::{Places, Source, scan};

fn found() -> Vec<Found> {
    let fixtures = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    scan(&Places {
        home: fixtures.join("home"),
        project: Some(fixtures.join("project")),
    })
}

fn all(found: &[Found]) -> BTreeSet<String> {
    found.iter().map(|row| row.key.clone()).collect()
}

fn key(found: &[Found], source: Source, name: &str) -> String {
    found
        .iter()
        .find(|row| row.source == source && row.name == name)
        .map(|row| row.key.clone())
        .unwrap_or_else(|| panic!("{name}"))
}

#[test]
fn nothing_picked_plans_nothing() {
    let found = found();
    assert!(plan(&found, &BTreeSet::new(), &Existing::default()).is_empty());
}

#[test]
fn picked_instructions_append_under_a_heading_after_what_is_saved() {
    let found = found();
    let picked = BTreeSet::from([
        key(&found, Source::ClaudeCode, "CLAUDE.md"),
        key(&found, Source::Codex, "AGENTS.md"),
    ]);
    let existing = Existing {
        instructions: "Be brief.".into(),
        ..Existing::default()
    };
    let plan = plan(&found, &picked, &existing);
    let text = plan.instructions.expect("new text");
    assert!(text.starts_with("Be brief.\n\n## From Claude Code: ~/.claude/CLAUDE.md\n\nUse British English."));
    assert!(text.contains("\n\n## From Codex: ~/.codex/AGENTS.md\n\nPrefer small pull requests.\n"));
}

#[test]
fn text_already_in_the_instructions_is_not_added_twice() {
    let found = found();
    let picked = BTreeSet::from([key(&found, Source::Codex, "AGENTS.md")]);
    let existing = Existing {
        instructions: "## Mine\n\nPrefer small pull requests.\n".into(),
        ..Existing::default()
    };
    let plan = plan(&found, &picked, &existing);
    assert_eq!(plan.instructions, None);
    assert_eq!(plan.skipped.len(), 1);
}

#[test]
fn a_server_in_two_tools_is_added_once_per_tool_with_the_later_one_tagged() {
    let found = found();
    let picked = BTreeSet::from([
        key(&found, Source::ClaudeCode, "github"),
        key(&found, Source::Cursor, "github"),
    ]);
    let plan = plan(&found, &picked, &Existing::default());
    let names: Vec<&str> = plan.mcp_servers.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["github", "github-cursor"]);
}

#[test]
fn what_nexus_already_has_is_skipped_not_replaced() {
    let found = found();
    let existing = Existing {
        skills: vec!["PDF-Tools".into()],
        mcp_servers: vec!["linear".into()],
        instructions: String::new(),
        no_instructions: false,
    };
    let plan = plan(&found, &all(&found), &existing);
    assert!(!plan.skills.iter().any(|s| s.name == "pdf-tools"));
    assert!(!plan.mcp_servers.iter().any(|s| s.name == "linear"));
    let skipped: Vec<&str> = plan.skipped.iter().map(|(_, why)| why.as_str()).collect();
    assert!(skipped.contains(&"A skill with this name is already in Nexus"));
    assert!(skipped.contains(&"A server with this name is already in Nexus"));
}

#[test]
fn instructions_past_the_bound_are_not_planned() {
    let mut found = found();
    found.retain(|row| matches!(row.item, Item::Instructions(_)));
    let big = "x".repeat(MAX_INSTRUCTIONS);
    let existing = Existing {
        instructions: big,
        ..Existing::default()
    };
    let plan = plan(&found, &all(&found), &existing);
    assert_eq!(plan.instructions, None);
    assert!(plan.skipped.iter().any(|(key, _)| key == "instructions"));
}

#[test]
fn an_account_without_instructions_still_imports_the_rest() {
    let found = found();
    let existing = Existing {
        no_instructions: true,
        ..Existing::default()
    };
    let plan = plan(&found, &all(&found), &existing);
    assert_eq!(plan.instructions, None);
    assert!(!plan.skills.is_empty());
    assert!(!plan.mcp_servers.is_empty());
    let instruction_rows = found.iter().filter(|row| matches!(row.item, Item::Instructions(_)));
    for row in instruction_rows {
        assert_eq!(
            existing.already(row),
            Some("Your Nexus account does not keep instructions yet")
        );
    }
}
