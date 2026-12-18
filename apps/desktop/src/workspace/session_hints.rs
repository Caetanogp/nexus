//! Two small words-and-state rules of the first session, kept as plain functions so each has a test.

use gpui_kit::SharedString;

use crate::i18n::tr;

/// What an empty project says under its name. The "+" that starts a session shows only when the pointer is on the
/// folder's row, and not on every folder. The visible "+" beside "Projects" adds a folder, so the line never says only "+".
pub(super) fn empty_project_hint(has_plus: bool) -> SharedString {
    if has_plus {
        tr("No sessions yet. Point at this folder and click + to start one.")
    } else {
        tr("No sessions yet. Use New session at the top to start one.")
    }
}

/// The font size of the empty-folder hint (`ui::note`'s `text_xs`).
pub(super) const HINT_SIZE: f32 = 12.;

/// The width the hint's text has in a sidebar `sidebar_width` wide: the list's 8 px padding on each side, the hint's
/// 24 px indent, and the note's 8 px padding on each side.
pub(super) fn empty_project_hint_room(sidebar_width: f32) -> f32 {
    sidebar_width - 2. * 8. - 24. - 2. * 8.
}

/// How tall the empty-folder hint's row is. The hint wraps, and its folding frame has a fixed height, so a hint taller
/// than one row ran into the row below it. `text_width` is the hint shaped on one line at [`HINT_SIZE`]; `room` is
/// [`empty_project_hint_room`]. Wrapping at word breaks wastes some of each line, so the line count allows 10% more
/// text than the room: an estimate, not a measure of the drawn lines. A line is 16 px, the note pads 6 px above and
/// below, and 4 px keep it off the next row. Never less than one row.
pub(super) fn empty_project_hint_height(text_width: f32, room: f32, row: f32) -> f32 {
    let lines = (text_width * 1.1 / room.max(1.)).ceil().max(1.);
    (12. + 16. * lines + 4.).max(row)
}

/// A chip's tooltip, only while its menu is closed. An open menu covers the same details the tooltip would repeat.
pub(super) fn tip_while_closed(open: bool, tip: SharedString) -> Option<SharedString> {
    (!open).then_some(tip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_folder_names_the_control_that_starts_a_session_in_it() {
        let with_plus = empty_project_hint(true);
        assert!(with_plus.contains("Point at this folder") && with_plus.contains('+'));
        let without = empty_project_hint(false);
        assert!(without.contains("New session") && !without.contains('+'));
    }

    /// A hint 250 px wide on one line, in sidebars as narrow, as wide by default and as wide as they go (220, 256, 360).
    #[test]
    fn the_empty_folder_row_is_as_tall_as_its_wrapped_hint_at_each_sidebar_width() {
        let row = 32.;
        let height = |sidebar: f32, text: f32| empty_project_hint_height(text, empty_project_hint_room(sidebar), row);
        assert_eq!(empty_project_hint_room(256.), 200.);
        // Narrow and default: two lines and their padding and gap.
        assert_eq!(height(220., 250.), 12. + 2. * 16. + 4.);
        assert_eq!(height(256., 250.), 12. + 2. * 16. + 4.);
        // Wide: one line, and the row keeps its own height, with no gap under the hint.
        assert_eq!(height(360., 250.), row);
        // A longer hint takes a third line in the narrowest sidebar.
        assert_eq!(height(220., 330.), 12. + 3. * 16. + 4.);
    }

    #[test]
    fn a_tooltip_waits_for_the_menu_to_close() {
        let tip = SharedString::from("Claude Code · Opus");
        assert_eq!(tip_while_closed(false, tip.clone()), Some(tip.clone()));
        assert_eq!(tip_while_closed(true, tip), None);
    }
}
