//! Where the Assistant's runtime runs, for a native shell: the composer's *Runs on* chip. The agent API's `GET` and
//! `PUT /agent/runs-on` read strictly, the three places and their words, as the kit's `agent-runs-on.ts` and Nexus UI's
//! chip have them. Its conversations, memory and trust stay in sync wherever it runs: only the runtime moves.
//!
//! An older API or Gateway answers 404: it reads as [`Read::Off`], and the shell draws no chip. A place the kit does not
//! know is left out of `allowed`.

use serde_json::{Value, json};

pub use crate::agent_composer::Read;
use crate::agent_composer::read_of;

/// `GET` reads the place in force and the places the organization's limit leaves; `PUT` with `{ "runsOn" }` saves one.
pub const RUNS_ON_PATH: &str = "/agent/runs-on";

/// The chip's tooltip and the picker's heading.
pub const RUNS_ON_LABEL: &str = "Runs on";

/// The three machines the runtime may sit on, in the picker's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Cloud,
    ThisComputer,
    OwnMachine,
}

impl Place {
    pub const ALL: [Place; 3] = [Place::Cloud, Place::ThisComputer, Place::OwnMachine];

    /// Its word on the wire.
    pub fn wire(self) -> &'static str {
        match self {
            Place::Cloud => "cloud",
            Place::ThisComputer => "this-computer",
            Place::OwnMachine => "own-machine",
        }
    }

    fn of(word: &str) -> Option<Place> {
        Place::ALL.into_iter().find(|place| place.wire() == word)
    }

    /// Its name, on the chip and in the picker.
    pub fn label(self) -> &'static str {
        match self {
            Place::Cloud => "Nexus Cloud",
            Place::ThisComputer => "This computer",
            Place::OwnMachine => "Your own machine",
        }
    }

    /// The one line the picker says about it. The idle minutes come from the limits, not from here.
    pub fn note(self) -> &'static str {
        match self {
            Place::Cloud => {
                "Works while your computer sleeps. Its machine sleeps when the agent stops and wakes when there is something to do."
            }
            Place::ThisComputer => {
                "Free and private. Report-backs and routines wait while this computer sleeps, and Nexus says so."
            }
            Place::OwnMachine => "Always on, under your control. You run it.",
        }
    }
}

/// The picker's line for a place the organization's limit rules out. It stays in the list, dimmed.
pub const NOT_ALLOWED: &str = "Your organization does not allow this.";

/// The place in force and what the limit leaves.
#[derive(Debug, Clone, PartialEq)]
pub struct RunsOnView {
    /// The saved place while it is allowed, else the one the agent API fell back to.
    pub runs_on: Place,
    pub allowed: Vec<Place>,
    /// The saved place is outside `allowed` now.
    pub limited: bool,
    /// The organization's limit could not be read: only Nexus Cloud is open.
    pub limit_error: bool,
}

impl RunsOnView {
    pub fn allows(&self, place: Place) -> bool {
        self.allowed.contains(&place)
    }

    /// The line under the picker when the saved place is not in force; None when it is.
    pub fn notice(&self) -> Option<&'static str> {
        if self.limited {
            Some("Your organization no longer allows the place you chose, so Nexus runs on another one.")
        } else if self.limit_error {
            Some("Nexus could not read your organization's limit, so only Nexus Cloud is open for now.")
        } else {
            None
        }
    }
}

fn view_of(value: &Value) -> Option<RunsOnView> {
    let runs_on = Place::of(value.get("runsOn")?.as_str()?)?;
    let allowed = value.get("allowed")?.as_array()?;
    Some(RunsOnView {
        runs_on,
        allowed: allowed.iter().filter_map(Value::as_str).filter_map(Place::of).collect(),
        limited: value.get("limited") == Some(&Value::Bool(true)),
        limit_error: value
            .get("limitError")
            .and_then(Value::as_str)
            .is_some_and(|error| !error.is_empty()),
    })
}

/// `GET` or `PUT /agent/runs-on`'s answer, from its status and body.
pub fn runs_on_read(status: u16, body: Option<&Value>) -> Read<RunsOnView> {
    read_of(status, body, view_of)
}

/// `PUT /agent/runs-on`'s body.
pub fn runs_on_body(place: Place) -> String {
    json!({ "runsOn": place.wire() }).to_string()
}

/// What a save that failed says. A place the organization's limit rules out (422) is not a retry.
pub fn failure_line(status: u16) -> &'static str {
    if status == 422 {
        "Your organization does not allow that place."
    } else {
        "Nexus could not save where it runs. Try again."
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_place_in_force_and_what_the_limit_leaves() {
        let body = json!({ "runsOn": "this-computer", "allowed": ["cloud", "this-computer", "mars"], "saved": true });
        let Read::Ok(view) = runs_on_read(200, Some(&body)) else {
            panic!("a view")
        };
        assert_eq!(view.runs_on, Place::ThisComputer);
        assert_eq!(
            view.allowed,
            vec![Place::Cloud, Place::ThisComputer],
            "an unknown place is left out"
        );
        assert!(view.allows(Place::Cloud) && !view.allows(Place::OwnMachine));
        assert_eq!(view.notice(), None);
    }

    #[test]
    fn a_missing_route_is_off_and_anything_else_unreadable_failed() {
        assert_eq!(runs_on_read(404, None), Read::Off);
        assert_eq!(
            runs_on_read(422, Some(&json!({ "error": "runs_on_not_allowed" }))),
            Read::Failed
        );
        assert_eq!(
            runs_on_read(200, Some(&json!({ "runsOn": "mars", "allowed": [] }))),
            Read::Failed
        );
        assert_eq!(runs_on_read(200, Some(&json!({ "runsOn": "cloud" }))), Read::Failed);
        assert_eq!(runs_on_read(200, None), Read::Failed);
    }

    #[test]
    fn a_fallback_or_an_unread_limit_says_so() {
        let limited = json!({ "runsOn": "cloud", "allowed": ["cloud"], "limited": true });
        let Read::Ok(view) = runs_on_read(200, Some(&limited)) else {
            panic!("a view")
        };
        assert!(view.notice().is_some_and(|line| line.contains("no longer allows")));
        let unread = json!({ "runsOn": "cloud", "allowed": ["cloud"], "limitError": "timeout" });
        let Read::Ok(view) = runs_on_read(200, Some(&unread)) else {
            panic!("a view")
        };
        assert!(view.notice().is_some_and(|line| line.contains("only Nexus Cloud")));
        // `limited` must be exactly true, and an empty error is no error.
        let odd = json!({ "runsOn": "cloud", "allowed": ["cloud"], "limited": "yes", "limitError": "" });
        let Read::Ok(view) = runs_on_read(200, Some(&odd)) else {
            panic!("a view")
        };
        assert_eq!(view.notice(), None);
    }

    #[test]
    fn the_body_and_the_failure_words() {
        assert_eq!(runs_on_body(Place::OwnMachine), r#"{"runsOn":"own-machine"}"#);
        assert_eq!(failure_line(422), "Your organization does not allow that place.");
        assert_eq!(failure_line(502), "Nexus could not save where it runs. Try again.");
        assert_eq!(
            Place::ALL.map(Place::label),
            ["Nexus Cloud", "This computer", "Your own machine"]
        );
    }
}
