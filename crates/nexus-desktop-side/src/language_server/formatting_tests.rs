use super::*;

fn edit(start: (u32, u32), end: (u32, u32), new_text: &str) -> TextEdit {
    TextEdit::new(
        lsp_types::Range::new(Position::new(start.0, start.1), Position::new(end.0, end.1)),
        new_text.into(),
    )
}

#[test]
fn unsorted_edits_use_the_original_utf16_positions_and_preserve_crlf() {
    let original = "// 🌱 \r\nx=1\r\n";
    let source = Rope::from(original);
    let edits = vec![
        edit((1, 2), (1, 2), " "),
        edit((0, 5), (0, 6), ""),
        edit((1, 1), (1, 1), " "),
    ];
    let patch = Patch::prepare(&source, edits).unwrap().unwrap();
    assert_eq!(patch.text(), "// 🌱\r\nx = 1\r\n");
    let selected = original.find('1').unwrap();
    let mapped = patch.selection(&source, selected..selected + 1);
    assert_eq!(&patch.text()[mapped], "1");
}

#[test]
fn rejects_an_invalid_range_without_applying_other_edits() {
    let source = Rope::from("🌱value\r\n");
    for invalid in [
        edit((0, 1), (0, 2), "x"),
        edit((0, 2), (0, 1), "x"),
        edit((0, 6), (0, 8), "x"),
        edit((2, 0), (2, 0), "x"),
    ] {
        assert!(Patch::prepare(&source, vec![edit((0, 2), (0, 2), " "), invalid]).is_err());
    }
    assert!(Patch::prepare(&source, vec![edit((0, 0), (0, 4), "x"), edit((0, 2), (0, 3), "y")]).is_err());
}

#[test]
fn handles_unchanged_documents_and_insertion_order_at_one_position() {
    let source = Rope::from("value");
    assert!(Patch::read(&source, Value::Null).unwrap().is_none());
    assert!(
        Patch::prepare(&source, vec![edit((0, 0), (0, 5), "value")])
            .unwrap()
            .is_none()
    );
    let patch = Patch::prepare(
        &source,
        vec![
            edit((0, 0), (0, 0), "let "),
            edit((0, 0), (0, 0), "mut "),
            edit((0, 0), (0, 5), "item"),
        ],
    )
    .unwrap()
    .unwrap();
    assert_eq!(patch.text(), "let mut item");
}
