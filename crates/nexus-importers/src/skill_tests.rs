use super::*;

#[test]
fn names_take_the_open_formats_alphabet() {
    assert_eq!(skill_name("Review PR").as_deref(), Some("review-pr"));
    assert_eq!(skill_name("git/commit").as_deref(), Some("git-commit"));
    assert_eq!(skill_name("--a__b--").as_deref(), Some("a-b"));
    assert_eq!(skill_name("ü").as_deref(), None);
    assert_eq!(skill_name(&"x".repeat(80)).map(|n| n.len()), Some(64));
}

#[test]
fn a_skill_keeps_name_and_description_and_names_what_it_leaves_out() {
    let text = "---\nname: PDF Tools\ndescription: Fill PDFs\nallowed-tools: Bash\n---\n\n# PDF\n\nDo it.\n";
    let (draft, notes) = draft(text, "folder", "skill").expect("a skill");
    assert_eq!(draft.name, "pdf-tools");
    assert_eq!(draft.description, "Fill PDFs");
    assert_eq!(
        draft.content,
        "---\nname: pdf-tools\ndescription: Fill PDFs\n---\n\n# PDF\n\nDo it.\n"
    );
    assert_eq!(notes, vec!["Leaves out its allowed-tools settings.".to_string()]);
}

#[test]
fn a_command_with_no_front_matter_takes_its_file_name_and_first_line() {
    let (draft, notes) = draft("# Title\n\nExplain the code.\n", "explain", "command").expect("a skill");
    assert_eq!(draft.name, "explain");
    assert_eq!(draft.description, "Explain the code.");
    assert!(notes.is_empty());
}

#[test]
fn a_description_yaml_would_misread_is_quoted() {
    let (draft, _) = draft("---\ndescription: \"Use when: a PR\"\n---\nbody\n", "x", "command").expect("a skill");
    assert!(
        draft.content.contains("description: \"Use when: a PR\"\n"),
        "{}",
        draft.content
    );
}

#[test]
fn no_name_no_skill() {
    assert!(draft("body", "ü", "command").is_none());
}
