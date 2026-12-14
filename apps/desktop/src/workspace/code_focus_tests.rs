//! What a sub-agent's view of the transcript draws (`place_in_focus`): only its part, from depth 0. What find reads
//! there, and what the composer's pill says.
use super::place_in_focus;
use crate::code::{AgentRow, Block};
use crate::workspace::code_find::{Part, focused_parts, focused_text};
use crate::workspace::composer::{ActivityKind, agent_activity};
use nexus_workbench::crew_fold::AgentStatus;

#[test]
fn find_reads_only_what_an_agents_view_shows() {
    let lead_message = inside(
        &["a"],
        Block::User {
            seq: 1,
            at: 0,
            text: "Also check #158".into(),
            from: None,
            rewound: false,
            images: 0,
            image_data: vec![],
        },
    );
    assert_eq!(focused_text(&agent("a"), Some(0)), Some("Fix CI"));
    assert_eq!(focused_text(&lead_message, Some(0)), Some("Also check #158"));
    assert_eq!(focused_text(&inside(&["a"], text()), Some(0)), Some("step"));
    assert_eq!(focused_text(&text(), None), None, "the lead's own text does not show");
    // Find reads every part that shows there; the lead's messages to it read as prompts.
    assert_eq!(
        focused_parts(&lead_message, Some(0)).into_vec(),
        [(Part::Prompt, "Also check #158")]
    );
    assert_eq!(
        focused_parts(&inside(&["a"], Block::Thinking("why".into(), None)), Some(0)).into_vec(),
        [(Part::Thinking, "why")]
    );
    assert!(focused_parts(&text(), None).is_empty());
}

#[test]
fn the_pill_says_how_the_agent_stands_not_the_lead() {
    assert_eq!(
        agent_activity(AgentStatus::Running).map(|a| a.kind),
        Some(ActivityKind::Working)
    );
    assert_eq!(
        agent_activity(AgentStatus::Needs).map(|a| a.kind),
        Some(ActivityKind::Waiting)
    );
    assert_eq!(agent_activity(AgentStatus::Done), None);
}

fn agent(call: &str) -> Block {
    Block::Agent(Box::new(AgentRow::of(
        call,
        &serde_json::json!({"prompt": "Fix CI"}),
        None,
    )))
}

fn inside(path: &[&str], block: Block) -> Block {
    Block::Inside {
        path: path.iter().map(|call| call.to_string()).collect(),
        block: Box::new(block),
    }
}

fn text() -> Block {
    Block::Text("step".into())
}

#[test]
fn the_whole_session_draws_what_its_open_rows_show() {
    let open = |call: &str| call == "a";
    assert_eq!(place_in_focus(&text(), None, open), Some(0));
    assert_eq!(place_in_focus(&inside(&["a"], text()), None, open), Some(1));
    assert_eq!(place_in_focus(&inside(&["b"], text()), None, open), None);
}

#[test]
fn an_agents_view_draws_only_its_part_from_depth_zero() {
    let closed = |_: &str| false;
    // The lead's own blocks and another agent's stay out.
    assert_eq!(place_in_focus(&text(), Some("a"), closed), None);
    assert_eq!(place_in_focus(&agent("b"), Some("a"), closed), None);
    assert_eq!(place_in_focus(&inside(&["b"], text()), Some("a"), closed), None);
    // Its own row (the lead's message to it) and its steps draw at the top level, though its row is folded.
    assert_eq!(place_in_focus(&agent("a"), Some("a"), closed), Some(0));
    assert_eq!(place_in_focus(&inside(&["a"], text()), Some("a"), closed), Some(0));
    // A nested agent's row is under the view's own: it draws there, and its steps only once it is opened.
    assert_eq!(
        place_in_focus(&inside(&["root", "a"], agent("c")), Some("a"), closed),
        Some(0)
    );
    assert_eq!(
        place_in_focus(&inside(&["root", "a", "c"], text()), Some("a"), closed),
        None
    );
    assert_eq!(
        place_in_focus(&inside(&["root", "a", "c"], text()), Some("a"), |call| call == "c"),
        Some(1)
    );
}
