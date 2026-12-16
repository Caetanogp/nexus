use core::prelude::v1::test;

use nexus_desktop_sessions::code::Block;

use super::{Scrollback, new_blocks, new_label};

#[test]
fn new_counts_what_arrived_after_the_reader_left_the_end() {
    let blocks: Vec<Block> = (0..4).map(|n| Block::Text(format!("block {n}"))).collect();
    let starts = [1, 5, 9, 12];
    assert_eq!(new_blocks(&blocks, &starts, 5), 2);
    assert_eq!(new_blocks(&blocks, &starts, 12), 0);

    let mut back = Scrollback::default();
    // At the end, a read shows nothing new.
    back.landed(false, 5, &blocks, &starts);
    assert_eq!(back.unseen(), 0);
    // Away: what starts after the last event shown before this read is new, and stays counted from there.
    back.landed(true, 5, &blocks[..3], &starts[..3]);
    assert_eq!(back.unseen(), 1);
    back.landed(true, 9, &blocks, &starts);
    assert_eq!(back.unseen(), 2);
    back.caught_up();
    assert_eq!(back.unseen(), 0);
    assert_eq!(new_label(3), "3 new");
}
