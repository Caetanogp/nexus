//! Why a theme, a layout or an account choice was refused.

use std::fmt;

/// A refusal: a stable `code` (the fixtures compare it) and where it applies (`dark.nx-bg`, `layout.focus.width`).
///
/// Codes: `not_object`, `unknown_field`, `no_mode`, `empty_mode`, `unknown_token`, `bad_colour`, `translucent_text`,
/// `low_contrast`, `bad_version`, `bad_name`, `bad_description`, `bad_list`, `unknown_id`, `duplicate_id`,
/// `essential_hidden`, `bad_focus_tool`, `bad_width`, `bad_open_on_start`, `bad_url`, `url_not_browser`,
/// `focus_hidden`, `bad_account`, `too_many_imported`, `bad_import_id`, `duplicate_import`, `unknown_choice`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub at: String,
}

impl Refusal {
    pub(crate) fn new(code: &'static str, at: impl Into<String>) -> Refusal {
        Refusal { code, at: at.into() }
    }

    /// The same refusal, inside `parent` (`focus` becomes `layout.focus`).
    pub(crate) fn under(self, parent: &str) -> Refusal {
        let at = if self.at.is_empty() {
            parent.to_string()
        } else {
            format!("{parent}.{}", self.at)
        };
        Refusal { at, ..self }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.at.is_empty() {
            write!(f, "{}", self.code)
        } else {
            write!(f, "{} at {}", self.code, self.at)
        }
    }
}

impl std::error::Error for Refusal {}
