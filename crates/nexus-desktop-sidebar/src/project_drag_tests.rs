//! The project drag's state.

use std::rc::Rc;

use super::{ProjectDragState, ProjectSlot, Spot};

fn slot(key: &str, pinned: bool) -> ProjectSlot {
    ProjectSlot {
        key: key.into(),
        pinned,
        listed: ["pin", "a", "b", "c"]
            .map(String::from)
            .into_iter()
            .collect::<Rc<[String]>>(),
        mixed: false,
    }
}

#[test]
fn a_project_lands_before_or_after_another_pinned_as_it_is() {
    let mut state = ProjectDragState::default();
    state.lift("a".into(), false);
    assert!(state.moved(&slot("c", false), true, true));
    assert_eq!(
        state.over,
        Some(Spot {
            key: "c".into(),
            after: true
        })
    );
    assert_eq!(
        state.dropped(&slot("c", false)).unwrap(),
        ["pin", "b", "c", "a"],
        "after c"
    );
    assert!(state.lifted.is_none(), "the drag is over");

    state.lift("c".into(), false);
    state.moved(&slot("a", false), true, false);
    assert_eq!(
        state.dropped(&slot("a", false)).unwrap(),
        ["pin", "c", "a", "b"],
        "before a"
    );
}

#[test]
fn a_pinned_project_or_itself_never_takes_the_drag() {
    let mut state = ProjectDragState::default();
    state.lift("a".into(), false);
    assert!(!state.moved(&slot("pin", true), true, false), "pinned stays above");
    assert!(!state.moved(&slot("a", false), true, true), "on itself");
    assert_eq!(state.over, None);
}

#[test]
fn leaving_one_project_never_clears_another_s_spot() {
    let mut state = ProjectDragState::default();
    state.lift("a".into(), false);
    state.moved(&slot("b", false), true, true);
    assert!(
        !state.moved(&slot("c", false), false, true),
        "out of c, which had nothing"
    );
    assert_eq!(state.over.as_ref().map(|spot| spot.key.as_str()), Some("b"));
    assert!(state.moved(&slot("b", false), false, true), "out of b");
    assert_eq!(state.over, None);
}

#[test]
fn a_drop_where_it_is_or_after_a_cancel_keeps_no_order() {
    let mut state = ProjectDragState::default();
    state.lift("a".into(), false);
    state.moved(&slot("b", false), true, false);
    assert_eq!(state.dropped(&slot("b", false)), None, "before b, where it is");
    state.lift("a".into(), false);
    state.moved(&slot("c", false), true, true);
    assert!(state.cancel());
    assert_eq!(state.dropped(&slot("c", false)), None);
    assert!(!state.cancel(), "nothing left to cancel");
}

#[test]
fn sections_and_projects_never_take_each_others_drags() {
    let mut state = ProjectDragState::default();
    let section = ProjectSlot {
        key: "section:a".into(),
        pinned: false,
        listed: ["section:a", "section:b", "section:c"].map(String::from).into(),
        mixed: false,
    };
    state.lift("section:b".into(), false);
    assert!(!state.moved(&slot("a", false), true, false));
    assert!(state.moved(&section, true, false));
    assert_eq!(
        state.dropped(&section).unwrap(),
        ["section:b", "section:a", "section:c"]
    );
    state.lift("a".into(), false);
    assert!(!state.moved(&section, true, true));
}

/// The new design's one list: two sections, then a pinned project and another.
fn mixed(key: &str) -> ProjectSlot {
    ProjectSlot {
        key: key.into(),
        pinned: key == "pin",
        listed: ["section:a", "section:b", "pin", "p"].map(String::from).into(),
        mixed: true,
    }
}

#[test]
fn in_the_one_list_a_project_moves_above_a_section() {
    let mut state = ProjectDragState::default();
    state.lift("p".into(), false);
    assert!(state.moved(&mixed("section:a"), true, false));
    assert_eq!(
        state.dropped(&mixed("section:a")).unwrap(),
        ["p", "section:a", "section:b", "pin"]
    );
}

#[test]
fn in_the_one_list_a_section_moves_below_a_project_pinned_or_not() {
    let mut state = ProjectDragState::default();
    state.lift("section:a".into(), false);
    assert!(state.moved(&mixed("pin"), true, true));
    assert_eq!(
        state.dropped(&mixed("pin")).unwrap(),
        ["section:b", "pin", "section:a", "p"]
    );
    state.lift("section:b".into(), false);
    assert!(state.moved(&mixed("p"), true, true));
    assert_eq!(
        state.dropped(&mixed("p")).unwrap(),
        ["section:a", "pin", "p", "section:b"]
    );
}
