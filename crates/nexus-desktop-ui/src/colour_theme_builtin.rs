//! The themes that ship with Nexus besides its own look, by the ids web keeps on the account: Graphite, Paper and
//! Harbor. Their palettes and checks are `nexus_theme_rules::builtin`'s, the same in every app.

use crate::colour_theme::ColourTheme;

/// The built-in theme with this id, or `None`.
pub fn find(id: &str) -> Option<ColourTheme> {
    nexus_theme_rules::builtin::find(id)
}
