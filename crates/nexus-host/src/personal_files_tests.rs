use super::*;
use nexus_workbench::personal_files::SkillFile;

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn places(home: &Path) -> Vec<(InstructionsFile, PathBuf)> {
    crate::provision::Places::with_vars(home.join(".nexus/host"), home.to_path_buf(), |_| None).instructions
}

fn claude(instructions: Option<&str>, skills: &[(&str, &str)]) -> PersonalFiles {
    PersonalFiles {
        agents: vec![AgentFiles {
            agent: "claude".into(),
            instructions: instructions.map(String::from),
            skills: skills
                .iter()
                .map(|(path, text)| SkillFile {
                    path: (*path).into(),
                    text: (*text).into(),
                })
                .collect(),
        }],
        left_out: Vec::new(),
    }
}

#[test]
fn writes_the_block_and_the_skills_then_removes_what_went() {
    let home = tempfile::tempdir().expect("home");
    let home = home.path();
    let md = home.join(".claude/CLAUDE.md");
    std::fs::create_dir_all(home.join(".claude/skills/machines-own")).expect("own skill");
    std::fs::write(home.join(".claude/skills/machines-own/SKILL.md"), "own").expect("own skill");
    std::fs::write(&md, "Machine notes.\n").expect("md");

    let first = claude(
        Some("Be brief.\n"),
        &[
            ("review/SKILL.md", "Review."),
            ("review/notes/more.md", "More."),
            ("old/SKILL.md", "Old."),
        ],
    );
    let report = apply(&places(home), &first);
    assert_eq!(report["claude"]["instructions"], "written");
    assert_eq!(report["claude"]["skills"], 2);
    assert_eq!(
        read(&md),
        format!("Machine notes.\n\n{BLOCK_BEGIN}\nBe brief.\n{BLOCK_END}\n")
    );
    let skills = home.join(".claude/skills");
    assert_eq!(read(&skills.join("review/notes/more.md")), "More.");
    assert_eq!(read(&skills.join("old/SKILL.md")), "Old.");

    // Again with less: the skill that went is removed, the machine's own stays, the block is replaced.
    let second = claude(Some("Be kind."), &[("review/SKILL.md", "Review 2.")]);
    let report = apply(&places(home), &second);
    assert_eq!(report["claude"]["removed"], 1);
    assert!(!skills.join("old").exists());
    assert!(!skills.join("review/notes").exists(), "a skill is written whole");
    assert_eq!(read(&skills.join("review/SKILL.md")), "Review 2.");
    assert_eq!(read(&skills.join("machines-own/SKILL.md")), "own");
    assert_eq!(
        read(&md),
        format!("Machine notes.\n\n{BLOCK_BEGIN}\nBe kind.\n{BLOCK_END}\n")
    );

    // Turned off: everything of ours goes, the rest stays.
    let report = apply(&places(home), &claude(None, &[]));
    assert_eq!(report["claude"]["instructions"], "written");
    assert_eq!(report["claude"]["removed"], 1);
    assert!(!skills.join("review").exists());
    assert!(!skills.join(MANIFEST).exists());
    assert_eq!(read(&skills.join("machines-own/SKILL.md")), "own");
    assert_eq!(read(&md), "Machine notes.\n");
}

#[test]
fn keeps_the_machines_own_skill_and_refuses_bad_paths() {
    let home = tempfile::tempdir().expect("home");
    let home = home.path();
    let skills = home.join(".claude/skills");
    std::fs::create_dir_all(skills.join("review")).expect("own skill");
    std::fs::write(skills.join("review/SKILL.md"), "own").expect("own skill");

    let files = claude(
        None,
        &[
            ("review/SKILL.md", "from the laptop"),
            ("../escape/SKILL.md", "x"),
            ("ok/../../x", "x"),
        ],
    );
    let report = apply(&places(home), &files);
    assert_eq!(report["claude"]["skills"], 0);
    assert_eq!(read(&skills.join("review/SKILL.md")), "own");
    assert!(!home.join(".claude/escape").exists());
    assert!(report["claude"]["skillsOutcome"].is_string(), "{report}");
}

#[test]
fn refuses_an_unknown_agent() {
    let home = tempfile::tempdir().expect("home");
    let mut files = claude(Some("x"), &[]);
    files.agents[0].agent = "someone".into();
    let report = apply(&places(home.path()), &files);
    assert_eq!(report["someone"]["refused"], "unknown agent");
    assert!(!home.path().join(".claude/CLAUDE.md").exists());
}

#[test]
fn a_tampered_manifest_never_reaches_outside() {
    let home = tempfile::tempdir().expect("home");
    let home = home.path();
    let skills = home.join(".claude/skills");
    std::fs::create_dir_all(&skills).expect("skills");
    std::fs::create_dir_all(home.join("keep")).expect("keep");
    std::fs::write(skills.join(MANIFEST), r#"{"skills":["../../keep"]}"#).expect("manifest");
    apply(&places(home), &claude(None, &[]));
    assert!(home.join("keep").exists());
}
