//! What find opens to show a match (`openings`), and how it closes it again (`Open::set`).

use std::collections::{HashMap, HashSet};

use super::{Open, Opening, Shown, drawn_output, openings, past_preview};
use crate::code::{Block, ToolCall, ToolOutput};
use crate::workspace::code_find::{FindMatch, Part};
use crate::workspace::code_folds::{self, Key, Place};
use crate::workspace::find_query::{FindOptions, Query};

/// A transcript and the rows open in it, as a `CodeView` holds them.
#[derive(Default)]
struct View {
    blocks: Vec<Block>,
    starts: Vec<i64>,
    folds: Vec<Place>,
    fold_open: HashMap<Key, bool>,
    fold_all: HashSet<i64>,
    open_tools: HashSet<String>,
    all_output: HashSet<String>,
    open_errors: HashSet<String>,
    thoughts_open: HashSet<i64>,
    open_agents: HashMap<String, bool>,
}

impl View {
    fn of(blocks: Vec<Block>) -> Self {
        let starts = (0..blocks.len() as i64).collect();
        let mut view = View {
            blocks,
            starts,
            ..Default::default()
        };
        view.relayout();
        view
    }

    fn relayout(&mut self) {
        self.folds = code_folds::layout(&self.blocks, &self.starts, &self.fold_open, &self.fold_all);
    }

    fn openings(&self, block: usize, part: Part) -> Vec<Opening> {
        let shown = Shown {
            blocks: &self.blocks,
            starts: &self.starts,
            folds: &self.folds,
            fold_open: &self.fold_open,
            fold_all: &self.fold_all,
            open_tools: &self.open_tools,
            all_output: &self.all_output,
            open_errors: &self.open_errors,
            thoughts_open: &self.thoughts_open,
            open_agents: &self.open_agents,
        };
        let found = FindMatch {
            block,
            part,
            occurrence: 0,
        };
        openings(&shown, found, &query("needle"))
    }

    fn open(&mut self) -> Open<'_> {
        Open {
            fold_open: &mut self.fold_open,
            fold_all: &mut self.fold_all,
            open_tools: &mut self.open_tools,
            all_output: &mut self.all_output,
            open_errors: &mut self.open_errors,
            thoughts_open: &mut self.thoughts_open,
            open_agents: &mut self.open_agents,
        }
    }

    /// Open everything in `openings`, as find does.
    fn apply(&mut self, openings: &[Opening]) {
        let mut open = self.open();
        for opening in openings {
            open.set(opening, true);
        }
        self.relayout();
    }
}

fn query(text: &str) -> Query {
    Query::new(text, FindOptions::default()).expect("a plain query compiles")
}

fn tool(id: &str, name: &str, output: &str) -> Block {
    Block::Tool {
        call_id: id.into(),
        name: name.into(),
        summary: String::new(),
        error: None,
        edit: None,
        images: Vec::new(),
        call: Box::new(ToolCall {
            id: id.into(),
            input: serde_json::Value::Null,
            output: Some(ToolOutput {
                text: output.into(),
                ..Default::default()
            }),
        }),
    }
}

fn turn() -> Block {
    Block::Turn {
        seq: 0,
        at: 0,
        status: nexus_workbench::event::TurnStatus::Completed,
        duration_ms: 0,
        cost_usd: None,
        tokens: 0,
        model: None,
        agent: None,
        reverted: false,
    }
}

fn tool_id(ix: usize) -> String {
    format!("call-{ix}")
}

#[test]
fn a_match_in_a_closed_card_opens_the_card_and_its_row() {
    let mut view = View::of(vec![
        tool("read", "Read", "a"),
        tool("bash", "Bash", "the needle"),
        tool("grep", "Grep", "b"),
        Block::Text("Done".into()),
        turn(),
    ]);
    assert!(view.folds[1].hidden);
    let openings = view.openings(1, Part::ToolOutput);
    assert_eq!(openings, [Opening::Fold(Key::Card(0)), Opening::Tool("bash".into())]);
    view.apply(&openings);
    assert!(!view.folds[1].hidden);
    assert!(view.openings(1, Part::ToolOutput).is_empty(), "it shows now");
    // A match in the call's summary needs only the card.
    view.fold_open.clear();
    view.relayout();
    assert_eq!(view.openings(1, Part::ToolCall), [Opening::Fold(Key::Card(0))]);
}

#[test]
fn a_match_among_the_earlier_steps_shows_them_and_a_match_in_a_fold_opens_it() {
    let blocks: Vec<Block> = (0..45)
        .map(|ix| tool(&tool_id(ix), "Edit", "the needle"))
        .chain([turn()])
        .collect();
    let mut view = View::of(blocks);
    // The card closed: it opens, then its earlier steps show.
    assert_eq!(
        view.openings(2, Part::ToolOutput),
        [
            Opening::Fold(Key::Card(0)),
            Opening::Earlier(0),
            Opening::Tool(tool_id(2))
        ]
    );
    // The card open already: only the earlier steps.
    view.fold_open.insert(Key::Card(0), true);
    view.relayout();
    assert_eq!(
        view.openings(2, Part::ToolOutput),
        [Opening::Earlier(0), Opening::Tool(tool_id(2))]
    );
    // A step after them shows with the card open.
    assert_eq!(view.openings(44, Part::ToolOutput), [Opening::Tool(tool_id(44))]);

    // Four reads beside an edit fold into one row in the open card.
    let mut view = View::of(vec![
        tool("r0", "Read", "a"),
        tool("r1", "Read", "the needle"),
        tool("r2", "Read", "b"),
        tool("r3", "Read", "c"),
        tool("edit", "Edit", "d"),
        turn(),
    ]);
    let openings = view.openings(1, Part::ToolOutput);
    assert_eq!(
        openings,
        [
            Opening::Fold(Key::Card(0)),
            Opening::Fold(Key::Fold(0)),
            Opening::Tool("r1".into())
        ]
    );
    view.apply(&openings);
    assert!(!view.folds[1].hidden);
}

#[test]
fn a_match_two_sub_agents_deep_opens_both_rows_outermost_first() {
    let mut view = View::of(vec![Block::Inside {
        path: vec!["a".into(), "b".into()],
        block: Box::new(Block::Thinking("the needle".into(), None)),
    }]);
    view.starts = vec![7];
    assert_eq!(
        view.openings(0, Part::Thinking),
        [
            Opening::Agent("a".into()),
            Opening::Agent("b".into()),
            Opening::Thought(7)
        ]
    );
    // The outer agent open already: only the inner one and the thought.
    view.open_agents.insert("a".into(), true);
    assert_eq!(
        view.openings(0, Part::Thinking),
        [Opening::Agent("b".into()), Opening::Thought(7)]
    );
    // An agent the person closed (false) opens like one never opened.
    view.open_agents.insert("b".into(), false);
    assert_eq!(view.openings(0, Part::Thinking)[0], Opening::Agent("b".into()));
}

#[test]
fn an_already_open_row_opens_nothing() {
    let mut view = View::of(vec![
        tool("read", "Read", "a"),
        tool("bash", "Bash", "the needle"),
        Block::Thinking("the needle".into(), None),
        Block::Text("the needle".into()),
        turn(),
    ]);
    view.fold_open.insert(Key::Card(0), true);
    view.open_tools.insert("bash".into());
    view.thoughts_open.insert(2);
    view.relayout();
    assert!(view.openings(1, Part::ToolOutput).is_empty());
    assert!(view.openings(2, Part::Thinking).is_empty());
    // An answer is never folded.
    assert!(view.openings(3, Part::Answer).is_empty());
}

#[test]
fn a_failed_rows_error_opens_by_its_call() {
    let mut failed = tool("x", "Bash", "");
    if let Block::Tool { error, call, .. } = &mut failed {
        *error = Some("the needle broke".into());
        call.output = None;
    }
    let view = View::of(vec![Block::Text("before".into()), failed, Block::Text("after".into())]);
    assert_eq!(view.openings(1, Part::ToolOutput), [Opening::Failed("x".into())]);
}

#[test]
fn a_match_past_the_lines_a_row_shows_opens_its_whole_output() {
    let text: String = (0..100)
        .map(|line| {
            if line == 50 {
                "the needle\n".to_string()
            } else {
                format!("line {line}\n")
            }
        })
        .collect();
    let needle = query("needle");
    assert!(past_preview(&text, &needle, 0));
    assert!(!past_preview("the needle\nshort", &needle, 0));
    let first: String = format!("the needle\n{}", "line\n".repeat(99));
    assert!(!past_preview(&first, &needle, 0), "in the first lines");
    let view = View::of(vec![Block::Text("before".into()), tool("long", "Bash", &text)]);
    assert_eq!(
        view.openings(1, Part::ToolOutput),
        [Opening::Tool("long".into()), Opening::AllOutput("long".into())]
    );
}

#[test]
fn marks_land_where_the_rows_lines_draw() {
    let text: String = (0..100).map(|line| format!("line {line:02}\n")).collect();
    let marks = |needle: &str| -> Vec<(std::ops::Range<usize>, ())> {
        query(needle)
            .ranges(&text)
            .into_iter()
            .map(|range| (range, ()))
            .collect()
    };
    let (shown, all) = drawn_output(&text, true, marks("line 99"));
    assert_eq!(&shown[all[0].0.clone()], "line 99");
    let (shown, cut) = drawn_output(&text, false, marks("line"));
    assert!(cut.len() < 100, "the lines left out draw no marks");
    for (range, ()) in &cut {
        assert_eq!(&shown[range.clone()], "line");
    }
    let (shown, last) = drawn_output(&text, false, marks("line 99"));
    assert_eq!(last.len(), 1);
    assert_eq!(&shown[last[0].0.clone()], "line 99");
}

#[test]
fn closing_undoes_only_what_is_still_as_find_left_it() {
    let mut view = View::of(vec![
        tool("read", "Read", "a"),
        tool("bash", "Bash", "the needle"),
        Block::Text("Done".into()),
        turn(),
    ]);
    let openings = view.openings(1, Part::ToolOutput);
    view.apply(&openings);
    // The person closes the card find opened, then find moves on.
    view.fold_open.insert(Key::Card(0), false);
    let mut open = view.open();
    assert!(!open.set(&Opening::Fold(Key::Card(0)), false));
    assert!(open.set(&Opening::Tool("bash".into()), false));
    assert_eq!(
        view.fold_open.get(&Key::Card(0)),
        Some(&false),
        "the person's toggle wins"
    );
    assert!(view.open_tools.is_empty());
    // Undone as find left it, a card goes back to how it starts.
    view.fold_open.insert(Key::Card(0), true);
    assert!(view.open().set(&Opening::Fold(Key::Card(0)), false));
    assert!(view.fold_open.is_empty());
}
