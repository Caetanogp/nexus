// Not `super::*`: that brings `gpui_kit`'s `test` attribute in over the standard one.
use super::{Section, list_max_height, scroll_top};

fn section(id: &str, name: &str) -> Section {
    Section {
        id: id.into(),
        name: name.into(),
    }
}

#[test]
fn the_list_opens_on_the_checked_section_else_the_top() {
    let sections: Vec<_> = (0..20)
        .map(|at| section(&format!("s{at}"), &format!("Section {at}")))
        .collect();
    // The first seven show without a scroll.
    for id in ["s0", "s6"] {
        assert_eq!(scroll_top(&sections, Some(id)), 0.);
    }
    // The eighth: one row and its gap down, so it is the last row shown.
    assert_eq!(scroll_top(&sections, Some("s7")), 31.);
    // The sixteenth: its bottom (16 rows and 15 gaps) at the list's bottom.
    assert_eq!(scroll_top(&sections, Some("s15")), 16. * 30. + 15. - list_max_height());
    // In no section, or in one deleted meanwhile: the top.
    assert_eq!(scroll_top(&sections, None), 0.);
    assert_eq!(scroll_top(&sections, Some("gone")), 0.);
}

#[test]
fn the_list_shows_seven_rows_before_it_scrolls() {
    // Seven 30px rows and the six 1px gaps between them.
    assert_eq!(list_max_height(), 216.);
}
