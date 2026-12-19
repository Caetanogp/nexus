use super::{PLAN_FOOT, PLAN_HEADING, PLAN_LEDE};

fn sentences(text: &str) -> Vec<&str> {
    text.split_inclusive(['.', '?', ':'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}

#[test]
fn the_plan_step_says_it_is_also_where_the_coding_agent_is_set_up() {
    assert!(PLAN_HEADING.contains("coding agent"));
    for agent in ["Claude Code", "Codex", "Antigravity"] {
        assert!(PLAN_LEDE.contains(agent), "names {agent}");
    }
    assert!(PLAN_LEDE.contains("install"));
}

#[test]
fn the_plan_step_explains_who_pays_without_the_word_auto() {
    assert!(!PLAN_LEDE.contains("Auto") && !PLAN_FOOT.contains("Auto"));
    assert!(PLAN_LEDE.contains("your plan pays"));
    assert!(PLAN_FOOT.contains("Nexus credits"));
    assert!(PLAN_FOOT.contains("paid per call"));
}

#[test]
fn each_way_on_says_what_it_does_to_the_first_answer_and_the_checklist() {
    // The button is named the way its label reads, so the person can match the line to it.
    assert!(PLAN_FOOT.contains("\u{201c}Use credits for now\u{201d}"));
    assert!(PLAN_FOOT.contains("Finish setup list"));
}

#[test]
fn the_plan_step_sentences_stay_short() {
    for text in [PLAN_HEADING, PLAN_LEDE, PLAN_FOOT] {
        for sentence in sentences(text) {
            assert!(sentence.split_whitespace().count() <= 20, "too long: {sentence}");
        }
    }
}
