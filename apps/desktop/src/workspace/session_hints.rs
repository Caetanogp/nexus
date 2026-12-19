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

    #[test]
    fn a_tooltip_waits_for_the_menu_to_close() {
        let tip = SharedString::from("Claude Code · Opus");
        assert_eq!(tip_while_closed(false, tip.clone()), Some(tip.clone()));
        assert_eq!(tip_while_closed(true, tip), None);
    }
}
