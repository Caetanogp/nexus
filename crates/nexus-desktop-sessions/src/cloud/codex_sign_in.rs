//! The card above a new cloud session's composer while Codex signs in on its machine, for a session on the person's
//! ChatGPT plan (design page "Codex", board C1). The code comes from the machine (`cloud:codex`,
//! `Machines::codex_login`); these are its words and rules, as plain functions.

use nexus_workbench::cloud_agent::signs_in_on_machine;
use nexus_workbench::event::{SessionAgent, Via};
use serde_json::Value;

/// Under the first message while the code waits.
pub const SENDS_WHEN_SIGNED_IN: &str = "Sends when Codex is signed in";

/// The card's title.
pub const TITLE: &str = "Sign in to ChatGPT on this machine";

/// The card's buttons.
pub const COPY: &str = "Copy the code";
pub const OPEN_AGAIN: &str = "Open the page again";
pub const TEAM_API: &str = "Use Team API instead";

/// A code the machine waits on: what to enter, where, and until when (ms since the epoch).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
    pub code: String,
    pub link: String,
    pub expires_at: i64,
}

/// The code the machine waits on, from Codex's latest word there; None once it is done or failed, and before it came.
pub fn waiting_code(login: Option<&Value>) -> Option<Code> {
    let login = login.filter(|login| login["state"] == "code")?;
    Some(Code {
        code: login["code"].as_str()?.to_string(),
        link: login["link"].as_str()?.to_string(),
        expires_at: login["expiresAt"].as_i64()?,
    })
}

/// Whether a start with `agent` paid by `via` shows the card now: its machine signs in first, and a code waits.
pub fn shows_card(agent: SessionAgent, via: Via, login: Option<&Value>) -> bool {
    signs_in_on_machine(agent, via) && waiting_code(login).is_some()
}

/// The card's note. It names the ChatGPT account to sign in as, when this computer knows it.
pub fn note(email: Option<&str>) -> String {
    let who = match email.map(str::trim).filter(|email| !email.is_empty()) {
        Some(email) => format!(", as {email}"),
        None => String::new(),
    };
    format!(
        "Enter this code on the page that opened{who}. The machine keeps this sign-in until it is deleted. Your \
         computer stays signed in."
    )
}

/// "Expires in 14 min", rounded up; "Expired" once it passed.
pub fn expires_line(expires_at: i64, now: i64) -> String {
    let left = expires_at - now;
    if left <= 0 {
        return "Expired".into();
    }
    format!("Expires in {} min", (left + 59_999) / 60_000)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_card_shows_only_while_a_codex_plan_session_waits_on_a_code() {
        let code = json!({"machine": "cm_1", "state": "code", "code": "K7QF-29XD",
            "link": "https://auth.openai.com/codex/device", "expiresAt": 900_000});
        assert_eq!(
            waiting_code(Some(&code)),
            Some(Code {
                code: "K7QF-29XD".into(),
                link: "https://auth.openai.com/codex/device".into(),
                expires_at: 900_000,
            })
        );
        assert!(shows_card(SessionAgent::Codex, Via::Subscription, Some(&code)));
        assert!(!shows_card(SessionAgent::Codex, Via::Nexus, Some(&code)));
        assert!(!shows_card(SessionAgent::Claude, Via::Subscription, Some(&code)));
        for other in [json!({"state": "done"}), json!({"state": "failed", "error": "x"})] {
            assert!(!shows_card(SessionAgent::Codex, Via::Subscription, Some(&other)));
        }
        assert!(!shows_card(SessionAgent::Codex, Via::Subscription, None));
    }

    #[test]
    fn the_note_names_the_account_when_known() {
        assert_eq!(
            note(Some("ana@acme.dev")),
            "Enter this code on the page that opened, as ana@acme.dev. The machine keeps this sign-in until it is \
             deleted. Your computer stays signed in."
        );
        assert!(note(Some(" ")).starts_with("Enter this code on the page that opened. The machine"));
    }

    #[test]
    fn the_expiry_rounds_up_to_whole_minutes() {
        assert_eq!(expires_line(14 * 60_000, 0), "Expires in 14 min");
        assert_eq!(expires_line(14 * 60_000 - 1, 0), "Expires in 14 min");
        assert_eq!(expires_line(1, 0), "Expires in 1 min");
        assert_eq!(expires_line(0, 0), "Expired");
    }
}
