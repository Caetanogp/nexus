use super::*;

fn places(home: &Path) -> Places {
    Places::with_vars(home.join(".nexus/host"), home.to_path_buf(), |_| None)
}

fn read(path: impl AsRef<Path>) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn context(sha: &str, personal: &str, project: Option<(&str, &str)>, skills: &[(&str, &str)]) -> Context {
    Context {
        sha256: sha.into(),
        personal: Instructions { text: personal.into() },
        project: project.map(|(name, text)| Project {
            id: "prj_1".into(),
            name: name.into(),
            text: text.into(),
        }),
        skills: skills
            .iter()
            .map(|(name, content)| Skill {
                id: format!("sk_{name}"),
                name: (*name).into(),
                version: 1,
                sha256: String::new(),
                content: (*content).into(),
            })
            .collect(),
    }
}

#[test]
fn each_agent_reads_the_persons_and_the_projects_instructions() {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let home = home.path();
    std::fs::create_dir_all(home.join(".claude")).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(home.join(".claude/CLAUDE.md"), "My own notes.\n").unwrap_or_else(|e| panic!("{e}"));
    let places = places(home);
    let ctx = context("h1", "Answer in Portuguese.", Some(("Web", "Use pnpm.")), &[]);
    let (_, failed) = apply(&places, &ctx, &[]);
    assert!(failed.is_empty(), "{failed:?}");

    let claude = read(home.join(".claude/CLAUDE.md"));
    assert!(claude.starts_with("My own notes.\n"), "{claude}");
    assert!(claude.contains("Answer in Portuguese."), "{claude}");
    assert!(
        !claude.contains("Use pnpm."),
        "Claude reads the project's from the parent folder: {claude}"
    );
    let codex = read(home.join(".codex/AGENTS.md"));
    assert!(
        codex.contains("Answer in Portuguese.") && codex.contains("Use pnpm."),
        "{codex}"
    );
    for name in ["CLAUDE.md", "AGENTS.md"] {
        let parent = read(home.join(name));
        assert!(parent.contains("# Project: Web\n\nUse pnpm."), "{name}: {parent}");
        assert!(!parent.contains("Portuguese"), "{name}: {parent}");
    }

    // Cleared in the account: the blocks go, the person's own text stays.
    let cleared = context("h2", "", None, &[]);
    apply(&places, &cleared, &[]);
    assert_eq!(read(home.join(".claude/CLAUDE.md")), "My own notes.\n");
    assert!(!home.join("CLAUDE.md").exists());
    assert!(!home.join("AGENTS.md").exists());
}

#[test]
fn skills_go_to_both_agents_and_leave_only_what_this_host_wrote() {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let home = home.path();
    let places = places(home);
    // The person's own skill of the same name as nothing of ours: kept.
    std::fs::create_dir_all(home.join(".claude/skills/mine")).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(home.join(".claude/skills/mine/SKILL.md"), "own").unwrap_or_else(|e| panic!("{e}"));

    let first = context(
        "h1",
        "",
        None,
        &[("release-notes", "---\nname: release-notes\n---\n"), ("../evil", "x")],
    );
    let (written, failed) = apply(&places, &first, &[]);
    assert_eq!(written, ["release-notes"]);
    assert_eq!(failed, ["skill ../evil"]);
    for agent in [".claude", ".codex"] {
        assert_eq!(
            read(home.join(agent).join("skills/release-notes/SKILL.md")),
            "---\nname: release-notes\n---\n"
        );
    }

    // A clash with the person's own folder is reported, and theirs stays.
    let clash = context("h2", "", None, &[("mine", "ours")]);
    let (written, failed) = apply(&places, &clash, &["release-notes".into()]);
    assert!(written.is_empty());
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!(read(home.join(".claude/skills/mine/SKILL.md")), "own");
    // release-notes left the account: gone from both agents.
    assert!(!home.join(".claude/skills/release-notes").exists());
    assert!(!home.join(".codex/skills/release-notes").exists());
}

#[test]
fn the_same_hash_writes_nothing_and_a_new_one_writes_again() {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let home = home.path();
    let places = places(home);
    let cache = home.join("cache.json");
    let ctx = context("h1", "Be brief.", None, &[]);
    assert_eq!(
        apply_and_keep(&places, &cache, None, ctx.clone(), 1),
        Outcome::Written { failed: vec![] }
    );
    let kept = read_cache(&cache).unwrap_or_else(|| panic!("kept"));
    assert_eq!(kept.fetched_at_ms, 1);

    // The person edits the file by hand; the same hash leaves it as it is.
    let md = home.join(".claude/CLAUDE.md");
    std::fs::write(&md, "touched\n").unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        apply_and_keep(&places, &cache, Some(kept.clone()), ctx, 2),
        Outcome::Unchanged
    );
    assert_eq!(read(&md), "touched\n");
    assert_eq!(read_cache(&cache).map(|c| c.fetched_at_ms), Some(1));

    let changed = context("h2", "Be thorough.", None, &[]);
    assert!(matches!(
        apply_and_keep(&places, &cache, Some(kept), changed, 3),
        Outcome::Written { .. }
    ));
    assert!(read(&md).contains("Be thorough."));
}

#[test]
fn only_an_unreachable_nexus_or_a_failed_write_is_told() {
    assert_eq!(Outcome::Nothing.notice(), None);
    assert_eq!(Outcome::Unchanged.notice(), None);
    assert_eq!(Outcome::Written { failed: vec![] }.notice(), None);
    let with_copy = Outcome::Unreachable {
        last: Some(1_797_000_000_000),
        why: "down".into(),
    };
    let notice = with_copy.notice().unwrap_or_default();
    assert!(
        notice.starts_with("Nexus could not be reached, so this session uses your instructions"),
        "{notice}"
    );
    assert!(notice.contains("UTC"), "{notice}");
    let without = Outcome::Unreachable {
        last: None,
        why: "down".into(),
    };
    assert!(without.notice().unwrap_or_default().contains("starts without"));
}

#[tokio::test]
async fn a_host_that_is_no_cloud_machine_does_nothing() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(refresh(dir.path(), places(dir.path()), 1).await, Outcome::Nothing);
}

#[tokio::test]
async fn nexus_out_of_reach_keeps_the_last_copy_and_says_when() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let host = dir.path().join(".nexus/host");
    std::fs::create_dir_all(&host).unwrap_or_else(|e| panic!("{e}"));
    // A Gateway on a port nothing listens on.
    std::fs::write(
        host.join("cloud.json"),
        r#"{"machineId":"cm_1","gatewayUrl":"http://127.0.0.1:9"}"#,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(
        host.join(nexus_credentials::machine_key::CREDENTIALS_FILE),
        r#"{"gateway":"http://127.0.0.1:9","token":"nx_test","label":"cm_1"}"#,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let places = places(dir.path());
    let kept = Cached {
        context: context("h1", "Be brief.", None, &[]),
        fetched_at_ms: 1_797_000_000_000,
        written_skills: vec![],
    };
    apply(&places, &kept.context, &[]);
    std::fs::write(host.join(CACHE_FILE), serde_json::to_vec(&kept).unwrap_or_default())
        .unwrap_or_else(|e| panic!("{e}"));
    let outcome = refresh(&host, places, 2).await;
    assert!(
        matches!(
            outcome,
            Outcome::Unreachable {
                last: Some(1_797_000_000_000),
                ..
            }
        ),
        "{outcome:?}"
    );
    assert!(read(dir.path().join(".claude/CLAUDE.md")).contains("Be brief."));
}
