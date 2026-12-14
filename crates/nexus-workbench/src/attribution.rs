//! The footer on a pull request Nexus opens from a session: "Made with Nexus · <link>". Off unless the
//! person turns it on (`Settings.pr_footer`). In its default-on-for-me mode it goes only on repositories the person owns,
//! never on a pull request into someone else's repository (a fork or an open source project): that takes the
//! person choosing `always`. Only the text of the new pull request changes; an open one is never edited.

use serde::{Deserialize, Serialize};

/// What the desktop sends with a pull request: the footer's text, and whether it may go only on the person's own repositories.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrFooter {
    pub text: String,
    #[serde(default)]
    pub own_repos_only: bool,
}

/// The footer the person chose, kept for the instructions every agent is given ([`agent_instruction`]): the desktop
/// sets it when settings load or change. None while the footer is off.
static AGENT_FOOTER: std::sync::Mutex<Option<PrFooter>> = std::sync::Mutex::new(None);

/// Tells the agents' instructions which footer the person chose (None: off). Sessions started after this carry it.
pub fn set_agent_footer(footer: Option<PrFooter>) {
    *AGENT_FOOTER.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = footer;
}

fn agent_footer() -> Option<PrFooter> {
    AGENT_FOOTER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

/// The line a session working in `dir` is given about the footer, for a pull request the agent opens itself
/// (`gh pr create`). None while the footer is off. In `ownRepos` the app decides it here, with the same check as its
/// own pull requests ([`crate::git::may_carry_footer`]): None unless `dir` is a GitHub repository the person owns
/// that is not a fork, and then the line is only about this repository, so the agent has no ownership call to make.
/// Runs the GitHub CLI in that mode (`path` finds it), so call it off the async workers.
pub fn agent_instruction_for(dir: &std::path::Path, path: &str) -> Option<String> {
    let footer = agent_footer()?;
    if !crate::git::may_carry_footer(dir, footer.own_repos_only, path) {
        return None;
    }
    instruction_for(Some(&footer))
}

fn instruction_for(footer: Option<&PrFooter>) -> Option<String> {
    let footer = footer?;
    Some(if footer.own_repos_only {
        format!(
            "When you open a pull request into this repository yourself, for example with `gh pr create` here, end its body with this line on its own: `{}`. Leave it off pull requests into any other repository.",
            footer.text
        )
    } else {
        format!(
            "When you open a pull request yourself, for example with `gh pr create`, end its body with this line on its own: `{}`.",
            footer.text
        )
    })
}

/// The address the footer links to: the person's invite page while their handle is known, else Nexus's home.
pub fn footer_link(handle: Option<&str>) -> String {
    match handle.map(str::trim).filter(|handle| !handle.is_empty()) {
        Some(handle) => format!("https://nexus.inc?via={}", encode(handle)),
        None => "https://nexus.inc".into(),
    }
}

/// `Made with Nexus · <link>`.
pub fn footer_text(link: &str) -> String {
    format!("Made with Nexus · {link}")
}

/// `body` with `footer` on a last line of its own, once: a body that already holds it, or an empty one, gets it
/// without a doubled blank line.
pub fn with_footer(body: &str, footer: &str) -> String {
    let body = body.trim_end();
    if body.contains(footer) {
        return body.to_string();
    }
    if body.is_empty() {
        return footer.to_string();
    }
    format!("{body}\n\n{footer}")
}

/// Whether the repository belongs to the person: its owner is their own login (case does not matter on GitHub).
pub fn owns(repo_owner: &str, login: &str) -> bool {
    let (owner, login) = (repo_owner.trim(), login.trim());
    !owner.is_empty() && owner.eq_ignore_ascii_case(login)
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (byte as char).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_to_the_invite_page_with_a_handle_and_home_without() {
        assert_eq!(footer_link(Some("maya")), "https://nexus.inc?via=maya");
        assert_eq!(footer_link(Some(" ")), "https://nexus.inc");
        assert_eq!(footer_link(None), "https://nexus.inc");
        assert_eq!(footer_link(Some("a b")), "https://nexus.inc?via=a%20b");
    }

    #[test]
    fn tells_the_agent_about_the_footer_only_while_it_is_on() {
        assert_eq!(instruction_for(None), None);
        let text = footer_text(&footer_link(None));
        let own = instruction_for(Some(&PrFooter {
            text: text.clone(),
            own_repos_only: true,
        }))
        .expect("on");
        assert!(own.contains(&text) && own.contains("into this repository"));
        let always = instruction_for(Some(&PrFooter {
            text: text.clone(),
            own_repos_only: false,
        }))
        .expect("on");
        assert!(always.contains(&text) && !always.contains("this repository"));
    }

    #[test]
    fn a_session_hears_of_the_footer_only_where_the_app_would_put_it() {
        // One test owns the process-wide choice, so nothing else races it.
        let dir = std::env::temp_dir().join(format!("nexus-footer-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let text = footer_text(&footer_link(None));
        set_agent_footer(None);
        assert_eq!(agent_instruction_for(&dir, ""), None, "off");
        set_agent_footer(Some(PrFooter {
            text: text.clone(),
            own_repos_only: true,
        }));
        assert_eq!(
            agent_instruction_for(&dir, ""),
            None,
            "my repositories: a folder that is no GitHub repository of the person's"
        );
        set_agent_footer(Some(PrFooter {
            text: text.clone(),
            own_repos_only: false,
        }));
        assert!(
            agent_instruction_for(&dir, "").is_some_and(|line| line.contains(&text)),
            "always"
        );
        set_agent_footer(None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn puts_the_footer_last_once() {
        let footer = footer_text("https://nexus.inc");
        assert_eq!(footer, "Made with Nexus · https://nexus.inc");
        assert_eq!(
            with_footer("Why\n\nBecause.\n", &footer),
            format!("Why\n\nBecause.\n\n{footer}")
        );
        assert_eq!(with_footer("", &footer), footer);
        let once = with_footer("Body", &footer);
        assert_eq!(with_footer(&once, &footer), once);
    }

    #[test]
    fn owns_only_its_own_login() {
        assert!(owns("Maya", "maya"));
        assert!(!owns("rust-lang", "maya"));
        assert!(!owns("", ""));
    }
}
