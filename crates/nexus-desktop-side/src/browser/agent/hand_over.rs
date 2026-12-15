//! No agent types a password, a card number or an ID. Before `browser_type` fills a field, the page script describes
//! it (`window.__nxPreview.describe`), and [`classify`] (`nexus_workbench::browser_routing::fields`) says whether the
//! field is one of these. Such a field is refused: the browser hands the tab to the person ([`HandOver`]), who fills it
//! from their password manager (the Keychain on a Mac) or on the provider's own page, then gives the browser back. A
//! sign-in the browser already holds stays reusable: its cookies live in the session's profile, and the agent never
//! needs the password itself.

pub(crate) use nexus_workbench::browser_routing::fields::{Kind, classify};

/// A hand-over on screen: what the field asks for, on which tab and site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HandOver {
    pub kind: Kind,
    pub tab: String,
    pub host: String,
}

impl HandOver {
    /// The pane's line: what the person fills, and how.
    pub(crate) fn notice(&self, agent: &str) -> String {
        format!(
            "{} needs {} on {}. Agents never type it: fill it yourself from your password manager, then give the \
             browser back.",
            agent,
            self.kind.noun(),
            self.host
        )
    }
}

/// What the agent hears: the field is refused, the person has the browser, and how to go on.
pub(crate) fn refusal(kind: Kind) -> String {
    format!(
        "This field asks for {}. No agent types a password, card number or ID. The browser is handed to the person, \
         who fills it from their password manager or on the provider's own page. Do not ask for the value in the chat. \
         Wait, then continue with browser_read once they give the browser back.",
        kind.noun()
    )
}

/// The notification's text.
pub(crate) const NOTICE: &str = "Fill in a sign-in or payment field yourself to continue your website task.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agent_hears_why_and_the_person_hears_how() {
        let text = refusal(Kind::Card);
        assert!(text.contains("a card number") && text.contains("browser_read"));
        let shown = HandOver {
            kind: Kind::Password,
            tab: "t1".into(),
            host: "example.com".into(),
        };
        assert_eq!(
            shown.notice("Claude Code"),
            "Claude Code needs a password on example.com. Agents never type it: fill it yourself from your password \
             manager, then give the browser back."
        );
        assert!(refusal(Kind::Password).contains("once they give the browser back"));
    }
}
