use super::*;

#[test]
fn a_slug_is_lower_case_with_single_hyphens() {
    assert_eq!(slug_of("My Setup!"), "my-setup");
    assert_eq!(slug_of("--dot.files__"), "dot-files");
    assert_eq!(slug_of("ÉCOLE"), "cole");
    assert_eq!(slug_of(&"a".repeat(80)).len(), SLUG_MAX);
}

#[test]
fn install_lines_match_the_setup_page() {
    let lines = install_lines("https://nexus.inc/maya/setups/kit", &["review".into()], &["kit".into()]);
    assert_eq!(lines[0].0, "Claude Code");
    assert_eq!(
        lines[0].1,
        [
            "mkdir -p ~/.claude/skills/review && curl -fsSL https://nexus.inc/maya/setups/kit/skills/review/SKILL.md -o ~/.claude/skills/review/SKILL.md",
            "mkdir -p .claude/rules && curl -fsSL https://nexus.inc/maya/setups/kit/rules/kit.md -o .claude/rules/kit.md",
        ]
    );
    assert_eq!(
        lines[1].1[1],
        "curl -fsSL https://nexus.inc/maya/setups/kit/rules/kit.md >> AGENTS.md"
    );
    assert_eq!(
        lines[2].1[1],
        "mkdir -p .cursor/rules && curl -fsSL https://nexus.inc/maya/setups/kit/cursor-rules/kit.md -o .cursor/rules/kit.mdc"
    );
}
