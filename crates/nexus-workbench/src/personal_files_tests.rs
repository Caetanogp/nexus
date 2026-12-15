use super::*;

fn write(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("folder");
    }
    std::fs::write(path, text).expect("file");
}

fn claude(files: &PersonalFiles) -> &AgentFiles {
    files
        .agents
        .iter()
        .find(|a| a.agent == "claude")
        .expect("Claude Code's files")
}

#[test]
fn reads_each_agents_instructions_and_skills() {
    let home = tempfile::tempdir().expect("home");
    let home = home.path();
    write(&home.join(".claude/CLAUDE.md"), "Be brief.\n");
    write(
        &home.join(".claude/skills/review/SKILL.md"),
        "---\nname: review\n---\nReview.\n",
    );
    write(&home.join(".claude/skills/review/notes/more.md"), "More.\n");
    // Not a skill: no SKILL.md.
    write(&home.join(".claude/skills/loose/README.md"), "x");
    write(&home.join(".claude/skills/.hidden/SKILL.md"), "x");
    write(&home.join("moved-codex/AGENTS.md"), "Codex rules.\n");

    let var = |name: &str| (name == "CODEX_HOME").then(|| home.join("moved-codex").into_os_string());
    let files = gather(home, var);
    let ids: Vec<&str> = files.agents.iter().map(|a| a.agent.as_str()).collect();
    assert_eq!(ids, vec!["claude", "codex"]);
    let claude = claude(&files);
    assert_eq!(claude.instructions.as_deref(), Some("Be brief.\n"));
    let paths: Vec<&str> = claude.skills.iter().map(|s| s.path.as_str()).collect();
    assert_eq!(paths, vec!["review/SKILL.md", "review/notes/more.md"]);
    assert_eq!(files.agents[1].instructions.as_deref(), Some("Codex rules.\n"));
    assert!(files.left_out.is_empty(), "{:?}", files.left_out);
}

#[test]
fn inlines_whole_line_imports() {
    let home = tempfile::tempdir().expect("home");
    let home = home.path();
    write(
        &home.join(".claude/CLAUDE.md"),
        "Top.\n@~/config/AGENTS.md\n@local.md\n@missing.md\nSee @inline.md here.\n",
    );
    write(&home.join("config/AGENTS.md"), "Shared.\n@nested.md");
    write(&home.join("config/nested.md"), "Nested.\n");
    write(&home.join(".claude/local.md"), "Local.\n");

    let files = gather(home, |_| None);
    assert_eq!(
        claude(&files).instructions.as_deref(),
        Some("Top.\nShared.\nNested.\nLocal.\n@missing.md\nSee @inline.md here.\n")
    );
}

#[test]
fn secrets_and_large_files_stay_here() {
    let home = tempfile::tempdir().expect("home");
    let home = home.path();
    write(
        &home.join(".claude/CLAUDE.md"),
        "Use sk-ant-oat01-abcdefghijklmnop1234567890 for calls.\n",
    );
    write(&home.join(".claude/skills/deploy/SKILL.md"), "Deploy.\n");
    write(&home.join(".claude/skills/deploy/.env"), "A=1\n");
    write(&home.join(".claude/skills/deploy/prod.pem"), "x\n");
    write(&home.join(".claude/skills/deploy/big.md"), &"a".repeat(MAX_FILE + 1));
    std::fs::write(home.join(".claude/skills/deploy/logo.png"), [0x89, 0x50, 0xff, 0xfe]).expect("png");

    let files = gather(home, |_| None);
    let claude = claude(&files);
    assert_eq!(claude.instructions, None, "a token stays here");
    let paths: Vec<&str> = claude.skills.iter().map(|s| s.path.as_str()).collect();
    assert_eq!(paths, vec!["deploy/SKILL.md"]);
    // The hidden .env is skipped without a note; the rest are noted.
    assert_eq!(files.left_out.len(), 4, "{:?}", files.left_out);
}

#[test]
fn stops_at_the_total() {
    let home = tempfile::tempdir().expect("home");
    let home = home.path();
    let chunk = "b".repeat(MAX_FILE - 1);
    for n in 0..(MAX_TOTAL / MAX_FILE + 2) {
        write(&home.join(format!(".claude/skills/s{n:02}/SKILL.md")), &chunk);
    }
    let files = gather(home, |_| None);
    let sent: usize = claude(&files).skills.iter().map(|s| s.text.len()).sum();
    assert!(sent <= MAX_TOTAL, "{sent}");
    assert!(!files.left_out.is_empty());
}

#[test]
fn secret_shapes() {
    // Joined here, so a secret scanner does not read the sample as a real token.
    assert!(looks_secret(&["token: ghp", "abcdefghijklmnopqrst1234"].join("_")));
    assert!(looks_secret("-----BEGIN OPENSSH PRIVATE KEY-----"));
    assert!(looks_secret("AKIAABCDEFGHIJ123456"));
    assert!(!looks_secret("Run task-runner and sk-learn; see gho_ docs."));
    assert!(!looks_secret("Prefer the skills-folder-layout-explained page."));
}

#[test]
fn skill_paths_stay_inside_the_folder() {
    assert!(safe_skill_path("review/SKILL.md"));
    assert!(safe_skill_path("review/notes/more.md"));
    for bad in [
        "SKILL.md",
        "../x/SKILL.md",
        "/etc/passwd",
        "a/../../b",
        "a/.git/config",
        "a\\b/c",
        "",
    ] {
        assert!(!safe_skill_path(bad), "{bad}");
    }
}

#[test]
fn debug_never_shows_the_text() {
    let files = PersonalFiles {
        agents: vec![AgentFiles {
            agent: "claude".into(),
            instructions: Some("private words".into()),
            skills: vec![SkillFile {
                path: "a/SKILL.md".into(),
                text: "more private words".into(),
            }],
        }],
        left_out: vec!["/home/ada/.claude/skills/a/.env".into()],
    };
    let shown = format!("{files:?}");
    assert!(!shown.contains("private"), "{shown}");
    assert!(!shown.contains("/home/ada"), "{shown}");
}

#[test]
fn none_names_every_agent_with_nothing() {
    let none = PersonalFiles::none();
    assert_eq!(none.agents.len(), agents().count());
    assert!(
        none.agents
            .iter()
            .all(|a| a.instructions.is_none() && a.skills.is_empty())
    );
}
