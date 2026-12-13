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
