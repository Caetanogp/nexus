//! Bring a section or project just made into the sidebar list's view, so the person does not look for it.
//!
//! New section (a project's or a session's menu, the new session's section chip) puts a head over the projects, with
//! its name to type, while the list may be scrolled far below it. A project made from the Projects head's "+" (New
//! project, Open a folder) or the project menu can land anywhere in the list. The window asks for the head with
//! `Sidebar::reveal` (below). The head, when it draws, carries a [`Reveal::marker`]: on its first prepaint the
//! marker scrolls the list to the head, and the ask is done. The head can draw a while after the ask: a folder added on
//! this computer joins the list when the runner answers, and a Gateway project when the list is read again.

use std::cell::RefCell;
use std::rc::Rc;

use crate::view::Sidebar;
use gpui_kit::prelude::*;
use gpui_kit::*;

/// The head the sidebar list still has to bring into view, shared with the marker the head draws.
#[derive(Clone, Default)]
pub struct Reveal(Rc<RefCell<Option<String>>>);

impl Reveal {
    /// Scroll to the head `key` names the next time it draws. A newer ask replaces an older one.
    pub fn ask(&self, key: impl Into<String>) {
        *self.0.borrow_mut() = Some(key.into());
    }

    /// The head the list still has to show, if any.
    #[cfg(any(test, feature = "test-support"))]
    pub fn asked(&self) -> Option<String> {
        self.0.borrow().clone()
    }

    /// For a head that `names` the asked key of (a project's own id or a copy's, or a section's key): an empty box over
    /// the head that scrolls `list` to it on its first prepaint. None when no ask names this head.
    pub fn marker(&self, names: impl Fn(&str) -> bool, list: &ScrollHandle) -> Option<AnyElement> {
        if !self.0.borrow().as_deref().is_some_and(names) {
            return None;
        }
        let asked = self.0.clone();
        let list = list.clone();
        let marker = canvas(
            move |head, window, _| {
                // Once: a later draw of the head leaves the list where the person scrolled it.
                if asked.borrow_mut().take().is_none() {
                    return;
                }
                let view = list.bounds();
                let offset = list.offset();
                let y = offset_to_show(
                    offset.y.into(),
                    list.max_offset().y.into(),
                    Row {
                        top: head.top().into(),
                        bottom: head.bottom().into(),
                    },
                    Row {
                        top: view.top().into(),
                        bottom: view.bottom().into(),
                    },
                );
                if y != f32::from(offset.y) {
                    list.set_offset(point(offset.x, px(y)));
                    // This frame is laid out already: the sidebar draws again at the new offset.
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();
        Some(marker.into_any_element())
    }
}

/// A row's top and bottom edges, in window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    pub top: f32,
    pub bottom: f32,
}

/// The list's offset (0 at the top, negative below it, down to `-max`) that shows `row` in `view`. A row the list
/// shows whole keeps the offset; another one comes to the middle of the list, as far as the list can scroll.
pub fn offset_to_show(offset: f32, max: f32, row: Row, view: Row) -> f32 {
    if row.top >= view.top && row.bottom <= view.bottom {
        return offset;
    }
    let middle = |row: Row| (row.top + row.bottom) / 2.;
    (offset + middle(view) - middle(row)).clamp(-max.max(0.), 0.)
}

impl Sidebar {
    /// Bring the head `key` names into the list's view when it next draws: a project's id, or a section's
    /// `project_groups::section_key`. The window asks through `sidebar.edit`.
    pub fn reveal(&mut self, key: &str, cx: &mut Context<Sidebar>) {
        self.reveal.ask(key);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: `gpui_kit::*` brings its own `test` macro over `#[test]`.
    use super::{Reveal, Row, offset_to_show};
    use gpui_kit::ScrollHandle;

    const VIEW: Row = Row {
        top: 100.,
        bottom: 500.,
    };

    #[test]
    fn a_row_in_sight_keeps_the_list_where_it_is() {
        let row = Row {
            top: 200.,
            bottom: 232.,
        };
        assert_eq!(offset_to_show(-40., 1000., row, VIEW), -40.);
    }

    #[test]
    fn a_row_below_the_list_comes_to_its_middle() {
        let row = Row {
            top: 884.,
            bottom: 916.,
        };
        // The row's middle (900) moves to the list's (300): 600 further down.
        assert_eq!(offset_to_show(0., 1000., row, VIEW), -600.);
    }

    #[test]
    fn a_row_above_the_list_comes_down_to_its_middle() {
        let row = Row { top: 0., bottom: 32. };
        assert_eq!(offset_to_show(-500., 1000., row, VIEW), -216.);
    }

    #[test]
    fn a_row_cut_by_the_edge_counts_as_out_of_sight() {
        let row = Row {
            top: 480.,
            bottom: 512.,
        };
        assert_eq!(offset_to_show(0., 1000., row, VIEW), -196.);
    }

    #[test]
    fn the_list_scrolls_no_further_than_it_can() {
        let low = Row {
            top: 2000.,
            bottom: 2032.,
        };
        assert_eq!(offset_to_show(0., 300., low, VIEW), -300.);
        let high = Row {
            top: -400.,
            bottom: -368.,
        };
        assert_eq!(offset_to_show(-100., 300., high, VIEW), 0.);
        // A list too short to scroll stays at the top.
        assert_eq!(offset_to_show(0., -5., low, VIEW), 0.);
    }

    #[test]
    fn the_marker_is_only_on_the_asked_project() {
        let reveal = Reveal::default();
        let list = ScrollHandle::new();
        let head = |ids: &'static [&'static str]| move |key: &str| ids.contains(&key);
        assert!(reveal.marker(head(&["a"]), &list).is_none());
        reveal.ask("b");
        assert!(reveal.marker(head(&["a"]), &list).is_none());
        // A copy of the project counts: one repository is one project in the list (`repo_groups.rs`).
        assert!(reveal.marker(head(&["a", "b"]), &list).is_some());
        // Drawing a marker does not use the ask up: only its prepaint does.
        assert_eq!(reveal.asked().as_deref(), Some("b"));
    }
}
