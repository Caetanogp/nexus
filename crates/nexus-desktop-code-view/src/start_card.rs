//! The pending linked-session decision's card, before other dock questions. The app's `session_start.rs` follows the
//! open session's start choices into it and draws it: its "Runs on" chip and the "Don't ask again" menu read their
//! state and their answer here.

use crate::action_card::ActionCard;
use gpui_kit::*;
use nexus_desktop_sessions::cloud::words::unavailable_line;
use nexus_workbench::linked::cloud::Location;
use nexus_workbench::session_choice::{Preference, StartChoice, StartPlace};
use serde_json::{Value, json};

/// The line under the chip with Cloud picked.
pub const CLOUD_LINE: &str = "New machine · ready in a few minutes";

/// What the session-start card keeps between frames: the request it shows, its focus, and what the person opened.
pub struct StartCard {
    pub answer: ActionCard,
    pub details: bool,
    /// The "Don't ask again" menu is open.
    pub options: bool,
    /// The "Runs on" menu is open.
    pub runs_on_menu: bool,
    /// The place the person picked on the chip. None: the card's own (`RunsOnView::asked`).
    pub picked: Option<RunsOn>,
    pub problem: Option<SharedString>,
}

impl StartCard {
    pub fn new(cx: &mut App) -> Self {
        Self {
            answer: ActionCard::new(cx),
            details: false,
            options: false,
            runs_on_menu: false,
            picked: None,
            problem: None,
        }
    }

    /// Forget what the person opened and picked: the card shows another request.
    pub fn reset(&mut self) {
        self.problem = None;
        self.details = false;
        self.options = false;
        self.runs_on_menu = false;
        self.picked = None;
    }

    /// What "Runs on" shows for `choice`, with the person's pick.
    pub fn runs_on(&self, choice: &StartChoice, gateway_closed: Option<&'static str>) -> Option<RunsOnView> {
        runs_on(choice, self.picked, gateway_closed)
    }
}

/// What "Runs on" shows for `choice` with `picked`, the person's pick. `gateway_closed` is Gateway's reason when cloud
/// machines are unavailable (`chips::cloud_closed`). None: the card has no place to pick, and shows no chip.
pub fn runs_on(
    choice: &StartChoice,
    picked: Option<RunsOn>,
    gateway_closed: Option<&'static str>,
) -> Option<RunsOnView> {
    let location = choice.location?;
    // A host that can't start a cloud child has no reason of Gateway's to give: the general line says it.
    let closed = if choice.cloud {
        gateway_closed
    } else {
        Some(gateway_closed.unwrap_or_else(|| unavailable_line(None)))
    };
    let wants_cloud = location == Location::Cloud;
    let asked = if wants_cloud && closed.is_none() {
        RunsOn::Cloud
    } else {
        RunsOn::Here
    };
    let picked = match picked {
        Some(RunsOn::Cloud) if closed.is_some() => RunsOn::Here,
        Some(picked) => picked,
        None => asked,
    };
    let line = match (picked, closed) {
        (RunsOn::Cloud, _) => CLOUD_LINE.to_string(),
        // The agent asked for Cloud and Cloud can't start: the line says why.
        (RunsOn::Here, Some(reason)) if wants_cloud => reason.to_string(),
        (RunsOn::Here, _) => choice.place(),
    };
    Some(RunsOnView {
        picked,
        asked,
        closed,
        line,
    })
}

/// A place on the card's chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunsOn {
    Here,
    Cloud,
}

impl RunsOn {
    pub fn location(self) -> Location {
        match self {
            Self::Here => Location::Local,
            Self::Cloud => Location::Cloud,
        }
    }
}

/// "Runs on" as the card draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunsOnView {
    /// The checked place, the chip's value.
    pub picked: RunsOn,
    /// Where the agent asks, as this card can start it: This computer while Cloud is closed.
    pub asked: RunsOn,
    /// Why Cloud can't start: Cloud is greyed with this line.
    pub closed: Option<&'static str>,
    /// The line beside the chip.
    pub line: String,
}

/// The person's answer on the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartAnswer {
    /// Do it here: the button, Esc or ×.
    Here,
    /// New session at the chip's place: the button or Ctrl/⌘↵.
    New,
    /// Don't ask again › Always start it: at `place`, saved for the project. None on a card with no place to pick.
    AlwaysNew(Option<StartPlace>),
    /// Don't ask again › Always do it here.
    AlwaysHere,
}

impl StartAnswer {
    pub fn preference(self) -> Preference {
        match self {
            Self::Here | Self::AlwaysHere => Preference::Here,
            Self::New | Self::AlwaysNew(_) => Preference::New,
        }
    }

    pub fn remember(self) -> bool {
        matches!(self, Self::AlwaysNew(_) | Self::AlwaysHere)
    }

    /// The place this answer starts the child at, sent as `location`. None: the card's own, or no child.
    pub fn location(self, runs_on: Option<&RunsOnView>) -> Option<Location> {
        let runs_on = runs_on?;
        match self {
            Self::Here | Self::AlwaysHere | Self::AlwaysNew(None) => None,
            Self::New => Some(runs_on.picked),
            Self::AlwaysNew(Some(StartPlace::Local)) => Some(RunsOn::Here),
            Self::AlwaysNew(Some(StartPlace::Cloud)) => Some(RunsOn::Cloud),
            Self::AlwaysNew(Some(StartPlace::Agent)) => Some(runs_on.asked),
        }
        .map(RunsOn::location)
    }

    /// `wb_session_start_answer`'s arguments. `location` and `place` are left out when there is none, as an older host
    /// expects.
    pub fn args(self, thread: &str, request: &str, runs_on: Option<&RunsOnView>) -> Value {
        let mut args = json!({
            "threadId": thread,
            "requestId": request,
            "choice": if self.preference() == Preference::New { "new" } else { "here" },
            "remember": self.remember(),
        });
        if let Some(location) = self.location(runs_on) {
            args["location"] = json!(location);
        }
        if let Self::AlwaysNew(Some(place)) = self
            && runs_on.is_some()
        {
            args["place"] = json!(place);
        }
        args
    }
}

#[cfg(test)]
#[path = "start_card_tests.rs"]
mod tests;
