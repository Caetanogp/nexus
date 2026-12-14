// Not `super::*`: that brings `gpui_kit`'s `test` attribute in over the standard one.
use super::{Choice, NO_SECTION, SHOWN_SECTIONS, Section, chip_label, choices, list_max_height, scroll_top, shows};

fn section(id: &str, name: &str) -> Section {
    Section {
        id: id.into(),
        name: name.into(),
    }
}

fn sections() -> Vec<Section> {
    vec![section("week", "This week"), section("default", "General")]
}

#[test]
fn only_a_session_with_a_repository_shows_the_chip() {
    assert!(shows(false, true));
    // No project, or a plain project: no chip.
    assert!(!shows(true, false));
    assert!(!shows(true, true));
    // A project still to pick: nothing to file yet.
    assert!(!shows(false, false));
}

#[test]
fn the_chip_names_the_picked_section_or_none() {
    let sections = sections();
    assert_eq!(chip_label(&sections, Some("week")), "This week");
    assert_eq!(chip_label(&sections, None), NO_SECTION);
    // A section deleted while New session was open picks none.
    assert_eq!(chip_label(&sections, Some("gone")), NO_SECTION);
}

#[test]
fn the_menu_lists_the_project_then_the_sections() {
    let sections = sections();
    let rows = choices(&sections, Some("week"), "nexus");
    assert_eq!(
        rows,
        vec![
            Choice {
                id: None,
                name: "nexus".into(),
                picked: false,
            },
            Choice {
                id: Some("week".into()),
                name: "This week".into(),
                picked: true,
            },
            Choice {
                id: Some("default".into()),
                name: "General".into(),
                picked: false,
            },
        ]
    );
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
    assert_eq!(SHOWN_SECTIONS, 7);
    // Seven 30px rows and the six 1px gaps between them.
    assert_eq!(list_max_height(), 216.);
}

#[test]
fn with_no_section_picked_the_project_is_checked() {
    let sections = sections();
    for pending in [None, Some("gone")] {
        let rows = choices(&sections, pending, "nexus");
        let checked: Vec<_> = rows.iter().filter(|row| row.picked).collect();
        assert_eq!(checked.len(), 1);
        assert_eq!(checked[0].id, None);
    }
}
