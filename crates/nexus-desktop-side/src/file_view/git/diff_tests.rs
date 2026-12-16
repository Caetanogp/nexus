use super::*;

#[test]
fn maps_unsaved_hunks_and_blame_to_utf8_offsets() {
    let first = Arc::new(Commit {
        id: "first".into(),
        author: "Nexus".into(),
        time: 0,
        summary: "Initial version".into(),
    });
    let last = Arc::new(Commit {
        id: "last".into(),
        author: "Nexus".into(),
        time: 0,
        summary: "Second version".into(),
    });
    let baseline = Baseline {
        tracked: true,
        text: "keep\r\nold\r\nstay\r\nremove at EOF\r\n".into(),
        commits: vec![Some(first.clone()), None, Some(last.clone()), None],
    };
    let text = "keep\nchanged 🌱\nnew\nstay\n";
    let inserted = text.find("new").unwrap();
    let stay = text.find("stay").unwrap();
    let result = Snapshot::compare(&baseline, text);
    assert_eq!(
        result.marks,
        [
            (5..inserted, Change::Modified),
            (inserted..stay, Change::Added),
            (text.len()..text.len(), Change::Deleted),
        ]
    );
    assert_eq!(
        result.blame,
        [
            Blame::Committed(first),
            Blame::Uncommitted,
            Blame::Uncommitted,
            Blame::Committed(last)
        ]
    );
}

#[test]
fn empty_files_and_final_newlines_have_distinct_ranges() {
    let empty = Baseline::default();
    assert!(Snapshot::compare(&empty, "").marks.is_empty());
    assert_eq!(Snapshot::compare(&empty, "abc").marks, [(0..3, Change::Added)]);
    let baseline = Baseline {
        tracked: true,
        text: "abc\n".into(),
        commits: vec![None],
    };
    assert_eq!(Snapshot::compare(&baseline, "").marks, [(0..0, Change::Deleted)]);
    assert_eq!(Snapshot::compare(&baseline, "abc").marks, [(0..3, Change::Modified)]);
}
