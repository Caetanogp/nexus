//! What a project menu's trust row offers (`project_trust_menu.rs`). Code projects and Gateway projects draw the same
//! row, so a person can always trust a project whose sessions are refused with `project_untrusted`.
//!
//! The row reads each copy's answer (`store.claude_trust`: `Some(true)`, `Some(false)` or `None`, never answered). It
//! offers Trust while any copy that answered is not trusted, and Untrust once all of them are. It hides only when no
//! copy answered since the menu opened: the reads still run, every read failed, or this window has no runner. Then
//! nothing is known to change, and a write would go to no copy.

/// The trust row of a project menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TrustRow {
    /// A write runs: a still "Saving…" row.
    Saving,
    /// A copy is not trusted (never answered, or Don't trust): Trust writes `true`.
    Trust,
    /// Every copy that answered is trusted: Untrust writes `false`.
    Untrust,
}

impl TrustRow {
    /// The row's label, before translation.
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Saving => "Saving…",
            Self::Trust => "Trust project",
            Self::Untrust => "Untrust project",
        }
    }

    /// The answer a click writes; None while a write runs.
    pub(super) fn writes(self) -> Option<bool> {
        match self {
            Self::Saving => None,
            Self::Trust => Some(true),
            Self::Untrust => Some(false),
        }
    }
}

/// The row for copies whose write runs (`saving`) and the `answers` of the copies that answered since the menu
/// opened. None hides the row.
pub(super) fn trust_row(saving: bool, answers: impl IntoIterator<Item = Option<bool>>) -> Option<TrustRow> {
    if saving {
        return Some(TrustRow::Saving);
    }
    let mut answers = answers.into_iter().peekable();
    answers.peek()?;
    if answers.all(|trusted| trusted == Some(true)) {
        Some(TrustRow::Untrust)
    } else {
        Some(TrustRow::Trust)
    }
}

#[cfg(test)]
#[path = "project_trust_row_tests.rs"]
mod tests;
