use serde_json::json;

use super::super::rules::SubsessionCardAction::*;
use super::*;

#[test]
fn the_task_card_quotes_the_prompt_on_one_line() {
    let input = json!({"agent": "claude", "prompt": "  Summarize the repo.\n\nEnd with a Tests: line. ", "title": "x"});
    assert_eq!(
        prompt_of(&input).as_deref(),
        Some("Summarize the repo. End with a Tests: line.")
    );
    assert_eq!(prompt_of(&json!({"prompt": "   "})), None);
    assert_eq!(prompt_of(&json!({"title": "x"})), None);
}

#[test]
fn only_a_prompt_past_two_lines_folds() {
    assert!(!prompt_folds("Summarize the repo."));
    assert!(!prompt_folds(&"a".repeat(PROMPT_TWO_LINES)));
    assert!(prompt_folds(&"a".repeat(PROMPT_TWO_LINES + 1)));
}

#[test]
fn the_tools_line_counts_and_hides_at_zero() {
    assert_eq!(tools_line(0), None);
    assert_eq!(tools_line(1).as_deref(), Some("Used 1 tool"));
    assert_eq!(tools_line(8).as_deref(), Some("Used 8 tools"));
}

#[test]
fn the_status_sentence_is_the_last_line_said() {
    assert_eq!(
        said_line("I read the README.\n\n- Reading the last three commits.\n").as_deref(),
        Some("Reading the last three commits.")
    );
    assert_eq!(said_line("## Done"), Some("Done".to_string()));
    assert_eq!(said_line("  \n "), None);
    assert_eq!(said_line("#"), None);
    let long = "a".repeat(SAID_CHARS + 20);
    let cut = said_line(&long).unwrap();
    assert_eq!(cut.chars().count(), SAID_CHARS);
    assert!(cut.ends_with('…'));
}

#[test]
fn a_running_childs_open_is_its_task_cards_link() {
    let placed = place(CardState::Running, &[Open, Message, Stop]);
    assert_eq!(placed.row, vec![Message, Stop]);
    assert!(placed.more.is_empty());
}

#[test]
fn a_child_that_needs_you_keeps_every_answer_in_its_row() {
    let placed = place(CardState::Needs, &[Allow, AllowSession, Deny, Open]);
    assert_eq!(placed.row, vec![Allow, AllowSession, Deny, Open]);
    assert!(placed.more.is_empty());
}

#[test]
fn a_finished_childs_discard_and_open_go_in_its_more_menu() {
    let placed = place(CardState::Completed, &[Merge, ReviewDiff, OpenPr, Discard]);
    assert_eq!(placed.row, vec![Merge, ReviewDiff, OpenPr]);
    assert_eq!(placed.more, vec![Open, Discard]);
    // Out of reach: no Discard, but Open stays in the menu.
    let placed = place(CardState::Failed, &[OpenPr]);
    assert_eq!(placed.row, vec![OpenPr]);
    assert_eq!(placed.more, vec![Open]);
}
