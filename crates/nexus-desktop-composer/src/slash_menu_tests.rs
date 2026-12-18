use super::{Chrome, SlashState, discovery::SourceState, foot, menu_rows, settle};
use crate::menu::RowKind;
use nexus_desktop_models::slash::{Action, SlashCommand};
use nexus_workbench::code_skills::Source;

fn agent(name: &str) -> SlashCommand {
    SlashCommand {
        name: name.into(),
        hint: String::new(),
        action: None,
        invocation: Some(format!("/{name}")),
        reason: None,
    }
}

fn nexus(name: &str) -> SlashCommand {
    SlashCommand {
        action: Some(Action::Restart),
        invocation: None,
        ..agent(name)
    }
}

fn names(rows: &[(SlashCommand, bool)]) -> Vec<(&str, bool)> {
    rows.iter()
        .map(|(row, arrived)| (row.name.as_str(), *arrived))
        .collect()
}

#[test]
fn shown_rows_keep_their_order_and_late_rows_join_the_end_of_their_group() {
    // First draw: the groups order the rows, nothing is marked.
    let first = settle(None, vec![agent("review"), nexus("restart"), agent("fix-review")]);
    assert_eq!(
        names(&first),
        [("restart", false), ("review", false), ("fix-review", false)]
    );

    // A read lands with a row that sorts first by name: it still joins the end of its group, marked arrived, and the
    // rows shown keep their places.
    let shown: Vec<String> = first.iter().map(|(row, _)| row.name.clone()).collect();
    let later = settle(
        Some(&shown),
        vec![agent("re-run"), agent("review"), nexus("restart"), agent("fix-review")],
    );
    assert_eq!(
        names(&later),
        [
            ("restart", false),
            ("review", false),
            ("fix-review", false),
            ("re-run", true)
        ]
    );

    // A row that left is simply gone; the others keep their order.
    let fewer = settle(Some(&shown), vec![agent("fix-review"), nexus("restart")]);
    assert_eq!(names(&fewer), [("restart", false), ("fix-review", false)]);
}

#[test]
fn the_highlight_follows_its_name_when_rows_land_above_it_and_a_press_waits_for_them_to_settle() {
    let mut state = SlashState::default();
    let rows = |list: &[&str]| list.iter().map(|name| agent(name)).collect::<Vec<_>>();
    let before = rows(&["review", "fix-review"]);
    state.remember("re", &before, Chrome::default());
    assert!(state.settled(), "the first draw is not a move");
    state.step("re".into(), &before, true);
    assert_eq!(state.active_for("re", &before), 1);

    let after = rows(&["re-run", "review", "fix-review"]);
    assert_eq!(state.active_for("re", &after), 2, "still fix-review");
    state.remember("re", &after, Chrome::default());
    assert!(!state.settled(), "rows just moved under the pointer");

    // Another query starts at the top and sorts afresh; so does a menu opened again.
    assert_eq!(state.active_for("fix", &after), 0);
    state.forget();
    assert!(state.settled());
    assert_eq!(
        names(&state.order("re", after.clone())),
        [("re-run", false), ("review", false), ("fix-review", false)]
    );
}

#[test]
fn the_foot_says_what_still_loads_then_what_failed_then_nothing() {
    use SourceState::{Failed, Loading};
    let says = |states: &[(Source, SourceState)], harness, skills| {
        foot(states, harness, skills).map(|foot| (foot.text.to_string(), foot.loading))
    };
    assert_eq!(
        says(&[(Source::Harness, Loading)], "Codex", true),
        Some(("Reading Codex skills…".into(), true))
    );
    assert_eq!(
        says(
            &[(Source::Harness, Loading), (Source::Mcp, Loading)],
            "Claude Code",
            false
        ),
        Some(("Reading Claude Code commands and MCP…".into(), true))
    );
    assert_eq!(
        says(
            &[(Source::Harness, Failed), (Source::Mcp, Loading)],
            "Claude Code",
            false
        ),
        Some(("Reading MCP commands…".into(), true)),
        "a read still out wins over a failure"
    );
    assert_eq!(
        says(&[(Source::Harness, Failed)], "Codex", true),
        Some(("Couldn’t read Codex skills".into(), false))
    );
    assert_eq!(says(&[], "Codex", true), None);
}

#[test]
fn a_first_read_holds_two_placeholders_under_skills_until_a_skill_row_lands() {
    let held = menu_rows(&[(nexus("restart"), false)], true, false);
    let kinds: Vec<_> = held.iter().map(|row| (row.group, row.kind)).collect();
    assert_eq!(
        kinds,
        [
            ("Commands", RowKind::Pick),
            ("Skills", RowKind::Placeholder),
            ("Skills", RowKind::Placeholder)
        ]
    );
    let landed = menu_rows(&[(nexus("restart"), false), (agent("review"), true)], true, false);
    assert!(landed.iter().all(|row| row.kind == RowKind::Pick));
    assert!(landed[1].arrived);
}

#[test]
fn mcp_prompts_follow_skills_under_their_own_group_named_by_prompt_with_the_server_as_hint() {
    let rows = settle(
        None,
        vec![agent("mcp__fixture__summarize"), agent("review"), nexus("restart")],
    );
    assert_eq!(
        names(&rows),
        [
            ("restart", false),
            ("review", false),
            ("mcp__fixture__summarize", false)
        ]
    );
    let live = menu_rows(&rows, false, false);
    assert_eq!(
        (live[2].group, live[2].name.as_ref(), live[2].hint.as_ref()),
        ("MCP", "/summarize", "fixture")
    );
    let saved = menu_rows(&rows, false, true);
    assert_eq!(saved[2].group, "MCP · from your last session");
}

#[test]
fn the_foot_line_or_placeholders_coming_or_going_hold_a_press_like_a_landed_row() {
    let state = SlashState::default();
    let rows = vec![agent("review")];
    let loading = Chrome {
        foot: true,
        placeholders: true,
    };
    state.remember("", &rows, loading);
    assert!(state.settled(), "the first draw is not a move");
    state.remember("", &rows, loading);
    assert!(state.settled(), "nothing changed");
    state.remember("", &rows, Chrome::default());
    assert!(!state.settled(), "the foot line left: the rows shifted");
}
