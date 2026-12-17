//! What a run's foot says when its steps cannot be read (design "Bot chat: runs you can't read", boards C1, C3, C4).
//! Gateway does not say why it refused a session, so a run on a computer gets the generic line until it does.

use nexus_desktop_models::bots::runs::Closed;

/// The line under a closed run's answer. `company` names the organization when the bot is a company bot: a refused
/// session is then the bot's own, not the person's. `live` says the run still works.
pub fn closed_line(why: Closed, company: Option<&str>, live: bool) -> String {
    match (why, company) {
        (Closed::HistoryOff, _) if live => "History is off on this bot's machine, so its steps are not kept.".into(),
        (Closed::HistoryOff, _) => "History is off on this bot's machine, so its steps were not kept.".into(),
        (Closed::Refused, Some(org)) => format!("{org}'s bot did this run. Only its owner sees the steps."),
        (Closed::Refused, None) if live => {
            "You can't open this run's steps. Its answer shows here when it ends.".into()
        }
        (Closed::Refused, None) => "You can't open this run's steps.".into(),
    }
}

#[cfg(test)]
#[path = "closed_line_tests.rs"]
mod tests;
