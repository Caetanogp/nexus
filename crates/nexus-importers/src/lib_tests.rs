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

/// Every file and folder under `root`: its path, its bytes, its permissions and when it last changed.
fn snapshot(root: &std::path::Path) -> Vec<(PathBuf, Vec<u8>, bool, Option<std::time::SystemTime>)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(&dir)
            .expect("read fixture folder")
            .map(|entry| entry.expect("fixture entry").path())
            .collect();
        entries.sort();
        for path in entries {
            let meta = std::fs::symlink_metadata(&path).expect("fixture metadata");
            let bytes = if meta.is_file() {
                std::fs::read(&path).expect("read fixture")
            } else {
                Vec::new()
            };
            if meta.is_dir() {
                stack.push(path.clone());
            }
            out.push((path, bytes, meta.permissions().readonly(), meta.modified().ok()));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).expect("make copy folder");
    for entry in std::fs::read_dir(from).expect("read fixture folder") {
        let entry = entry.expect("fixture entry");
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("copy fixture");
        }
    }
}

#[test]
fn scanning_and_planning_never_write_to_the_tools_folders() {
    let root = std::env::temp_dir().join(format!("nexus-importers-nowrite-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    copy_dir(&fixtures(), &root);
    let before = snapshot(&root);
    let places = Places {
        home: root.join("home"),
        project: Some(root.join("project")),
    };
    let found = scan(&places);
    assert!(!found.is_empty());
    let picked = found.iter().map(|row| row.key.clone()).collect();
    let planned = plan(&found, &picked, &Existing::default());
    assert!(!planned.is_empty());
    // A second scan, as "Scan again" does.
    let _ = scan(&places);
    let after = snapshot(&root);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(before, after, "Bring your setup changed a file in the tools' folders");
}

#[test]
fn a_rescan_after_an_import_picks_up_nothing_already_imported() {
    let found = scan(&places(true));
    let picked = found.iter().map(|row| row.key.clone()).collect();
    let planned = plan(&found, &picked, &Existing::default());
    // What Nexus has once that plan is saved.
    let existing = Existing {
        skills: planned.skills.iter().map(|skill| skill.name.clone()).collect(),
        mcp_servers: planned.mcp_servers.iter().map(|server| server.name.clone()).collect(),
        instructions: planned.instructions.clone().unwrap_or_default(),
        no_instructions: false,
    };
    let again = scan(&places(true));
    let fresh: Vec<&str> = again
        .iter()
        .filter(|row| existing.already(row).is_none())
        .map(|row| row.key.as_str())
        .collect();
    // A row skipped in the first plan (a second skill of the same name) is the only kind that may stay new.
    let skipped: Vec<&str> = planned.skipped.iter().map(|(key, _)| key.as_str()).collect();
    assert!(
        fresh.iter().all(|key| skipped.contains(key)),
        "rows offered again after an import: {fresh:?}"
    );
    let picked = again.iter().map(|row| row.key.clone()).collect();
    assert!(plan(&again, &picked, &existing).is_empty());
}
