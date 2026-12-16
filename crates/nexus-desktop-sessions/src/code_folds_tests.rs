use std::collections::{HashMap, HashSet};

use super::{Key, Place, layout};
use crate::code::Block;

fn tool(name: &str) -> Block {
    Block::Tool {
        call_id: String::new(),
        name: name.into(),
        summary: String::new(),
        error: None,
        edit: None,
        images: Vec::new(),
        call: Default::default(),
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

fn no() -> (HashMap<Key, bool>, HashSet<i64>) {
    (HashMap::new(), HashSet::new())
}

fn seqs(len: usize) -> Vec<i64> {
    (0..len as i64).collect()
}

#[test]
fn an_open_screenshot_card_keeps_routine_steps_folded() {
    let mut screenshot = tool("Read");
    let Block::Tool { images, .. } = &mut screenshot else {
        unreachable!()
    };
    images.push(crate::code_media::ToolImage {
        name: "screenshot.png".into(),
        media_type: "image/png",
        image: std::sync::Arc::new(gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, Vec::new())),
    });
    let blocks = [
        screenshot,
        tool("Read"),
        tool("Read"),
        tool("Read"),
        tool("Read"),
        Block::Text("Done".into()),
        turn(),
    ];
    let keys = seqs(blocks.len());
    let (mut open, all) = no();
    let places = layout(&blocks, &keys, &open, &all);
    assert!(!places[0].header.as_ref().expect("screenshot card").open);
    assert!(places[..5].iter().all(|place| place.hidden));
    open.insert(Key::Card(0), true);
    let places = layout(&blocks, &keys, &open, &all);
    assert!(places[0].header.as_ref().expect("screenshot card").open);
    assert!(
        !places[0].hidden,
        "a returned screenshot stays visible after the turn ends"
    );
    assert!(places[1..5].iter().all(|place| place.hidden));
    assert!(
        places[1].fold.is_some(),
        "routine work still folds beside the screenshot"
    );
}

#[test]
fn a_finished_run_of_routine_steps_closes_to_its_header() {
    let blocks = [
        tool("Read"),
        tool("Bash"),
        tool("Grep"),
        Block::Text("Done".into()),
        turn(),
    ];
    let keys = seqs(blocks.len());
    let (open, all) = no();
    let places = layout(&blocks, &keys, &open, &all);
    let head = places[0].header.as_ref().expect("a header");
    assert_eq!(head.label, "Explored a file, ran a command");
    assert!(!head.open);
    assert!(places[..3].iter().all(|place| place.hidden));
    assert!(!places[3].hidden);
}

#[test]
fn the_run_still_working_starts_closed_and_preserves_the_persons_choice() {
    let mut blocks = vec![tool("Read"), tool("Bash")];
    let (mut open, all) = no();
    let places = layout(&blocks, &seqs(blocks.len()), &open, &all);
    assert!(!places[0].header.as_ref().expect("a header").open);
    assert!(places.iter().all(|place| place.hidden));

    open.insert(Key::Card(0), true);
    blocks.push(tool("Bash"));
    let places = layout(&blocks, &seqs(blocks.len()), &open, &all);
    assert!(places[0].header.as_ref().expect("a header").open);
    assert!(places.iter().all(|place| !place.hidden && place.depth == 1));

    open.insert(Key::Card(0), false);
    blocks.push(tool("Bash"));
    assert!(
        layout(&blocks, &seqs(blocks.len()), &open, &all)
            .iter()
            .all(|place| place.hidden)
    );
    blocks.push(turn());
    assert!(
        layout(&blocks, &seqs(blocks.len()), &open, &all)[..4]
            .iter()
            .all(|place| place.hidden)
    );
}

#[test]
fn an_edit_starts_closed_and_four_reads_beside_it_fold_when_opened() {
    let blocks = [
        tool("Read"),
        tool("Read"),
        tool("Read"),
        tool("Read"),
        tool("Edit"),
        turn(),
    ];
    let keys = seqs(blocks.len());
    let (mut open, all) = no();
    let places = layout(&blocks, &keys, &open, &all);
    assert!(!places[0].header.as_ref().expect("a header").open);
    assert!(places[..5].iter().all(|place| place.hidden));
    open.insert(Key::Card(0), true);
    let places = layout(&blocks, &keys, &open, &all);
    assert!(places[0].header.as_ref().expect("a header").open);
    let fold = places[0].fold.as_ref().expect("a fold");
    assert_eq!(fold.label, "Explored 4 files");
    assert_eq!(fold.facts.as_deref(), Some("4 steps"));
    assert!(places[..4].iter().all(|place| place.hidden));
    assert!(!places[4].hidden);

    open.insert(Key::Fold(0), true);
    assert!(
        layout(&blocks, &keys, &open, &all)[..5]
            .iter()
            .all(|place| !place.hidden)
    );
    open.insert(Key::Card(0), false);
    assert!(
        layout(&blocks, &keys, &open, &all)[..5]
            .iter()
            .all(|place| place.hidden)
    );
    open.insert(Key::Card(0), true);
    assert!(
        layout(&blocks, &keys, &open, &all)[..5]
            .iter()
            .all(|place| !place.hidden)
    );
}

#[test]
fn what_the_person_opened_stays_open_by_its_key() {
    let blocks = [tool("Read"), tool("Bash"), turn()];
    let keys = [10, 11, 12];
    let (mut open, all) = no();
    open.insert(Key::Card(10), true);
    assert!(
        layout(&blocks, &keys, &open, &all)
            .iter()
            .take(2)
            .all(|place| !place.hidden)
    );
    // An older page put two blocks above: the same card is now at 2, with the same event seq key.
    let older = [Block::Text("a".into()), turn(), tool("Read"), tool("Bash"), turn()];
    let older_keys = [1, 2, 10, 11, 12];
    assert!(!layout(&older, &older_keys, &open, &all)[2].hidden);
}

#[test]
fn a_closing_card_keeps_its_rows_drawing_on_the_rail_while_they_fold() {
    let blocks = [tool("Read"), tool("Bash"), Block::Text("Done".into()), turn()];
    let keys = [10, 11, 12, 13];
    let (mut open, all) = no();
    open.insert(Key::Card(10), true);
    let opened = layout(&blocks, &keys, &open, &all);
    open.insert(Key::Card(10), false);
    let closed = layout(&blocks, &keys, &open, &all);
    let fold_keys = super::fold_keys(&blocks, &keys);
    let mut moving = super::Moving::default();
    moving.note(&fold_keys, &opened, &fold_keys, &closed);
    assert_eq!(moving.depth(10), Some(1), "a step folds away at its rail depth");
    assert_eq!(moving.depth(11), Some(1));
    assert_eq!(moving.depth(12), None, "the answer under the card never moved");
}

#[test]
fn subagent_steps_inserted_above_a_card_trigger_no_fold_motion_or_remeasure() {
    let nested = |n: i64| Block::Inside {
        path: vec!["agent".into()],
        block: Box::new(tool(&format!("Read-{n}"))),
    };
    let before = [
        nested(1),
        tool("Read"),
        tool("Grep"),
        Block::Text("Answer".into()),
        turn(),
    ];
    let before_keys = [2, 10, 11, 12, 13];
    let after = [
        nested(1),
        nested(2),
        tool("Read"),
        tool("Grep"),
        Block::Text("Answer".into()),
        turn(),
    ];
    let after_keys = [2, 20, 10, 11, 12, 13];

    for is_open in [false, true] {
        let (mut open, all) = no();
        if is_open {
            open.insert(Key::Card(10), true);
        }
        let old = layout(&before, &before_keys, &open, &all);
        let new = layout(&after, &after_keys, &open, &all);
        let old_fold_keys = super::fold_keys(&before, &before_keys);
        let new_fold_keys = super::fold_keys(&after, &after_keys);
        assert_eq!(new[2].header.as_ref().unwrap().open, is_open);
        assert_eq!(new[2].hidden, !is_open);

        let mut moving = super::Moving::default();
        moving.note(&old_fold_keys, &old, &new_fold_keys, &new);
        for key in after_keys {
            assert_eq!(moving.depth(key), None, "key {key} must not animate on mid-list insert");
        }
        assert!(
            super::changed_indices(&old_fold_keys, &old, &new_fold_keys, &new).is_empty(),
            "no existing block changed its fold place"
        );
    }
}

#[test]
fn non_fold_blocks_sharing_a_seq_cannot_overwrite_fold_diff_maps() {
    let page = Block::Page {
        page_id: "pag_1".into(),
        title: Some("Notes".into()),
        turn: 1,
        seq: 12,
        written: false,
    };
    let blocks = [tool("Read"), tool("Grep"), Block::Text("hi".into()), page, turn()];
    let starts = [10, 11, 12, 12, 13];
    let keys = super::fold_keys(&blocks, &starts);
    assert_eq!(keys, vec![Some(10), Some(11), None, None, None]);
}

#[test]
fn a_lone_step_and_the_plumbing_draw_as_before() {
    let blocks = [
        tool("Bash"),
        Block::Text("x".into()),
        tool("ToolSearch"),
        tool("Read"),
        turn(),
    ];
    let keys = seqs(blocks.len());
    let (open, all) = no();
    assert!(
        layout(&blocks, &keys, &open, &all)
            .iter()
            .all(|place| *place == Place::default())
    );
}

#[test]
fn a_long_card_offers_its_earlier_steps() {
    let mut blocks: Vec<Block> = (0..45).map(|_| tool("Edit")).collect();
    blocks.push(turn());
    let keys = seqs(blocks.len());
    let (mut open, mut all) = no();
    open.insert(Key::Card(0), true);
    let places = layout(&blocks, &keys, &open, &all);
    assert_eq!(places[0].earlier, Some((0, 5)));
    assert!(places[..5].iter().all(|place| place.hidden));
    all.insert(0);
    assert!(layout(&blocks, &keys, &open, &all).iter().all(|place| !place.hidden));
}
#[test]
fn nested_agent_work_keeps_its_own_visibility_outside_routine_cards() {
    let nested = Block::Inside {
        path: vec!["agent".into()],
        block: Box::new(tool("Read")),
    };
    let blocks = [tool("Read"), tool("Bash"), nested, tool("Read"), tool("Bash"), turn()];
    let keys = seqs(blocks.len());
    let (open, all) = no();
    let places = layout(&blocks, &keys, &open, &all);
    assert!(places[0].header.is_some());
    assert!(places[0].hidden && places[1].hidden);
    assert_eq!(places[2], Place::default(), "agent rows use their own fold state");
    assert!(places[3].header.is_some(), "routine cards never cross an agent body");
    assert!(places[3].hidden && places[4].hidden);
}

#[test]
fn a_message_sent_into_the_run_leaves_its_layout_as_it_was() {
    let message = Block::User {
        seq: 3,
        at: 0,
        text: "also check the tests".into(),
        from: None,
        rewound: false,
        images: 0,
        image_data: Vec::new(),
    };
    let working = [tool("Read"), tool("Bash")];
    let sent = [tool("Read"), tool("Bash"), message];
    let (open, all) = no();
    assert_eq!(
        layout(&sent, &seqs(sent.len()), &open, &all)[..2],
        layout(&working, &seqs(working.len()), &open, &all)[..2]
    );
}
