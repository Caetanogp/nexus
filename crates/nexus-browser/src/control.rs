//! Who drives a browser tab: the person, or the agent while the tab allows it. "Allow agent control", "Take over" and
//! "Stop" each end the agent's action in progress (a new control epoch), so its result is dropped. Both apps keep each
//! tab's state their own way and decide by these rules.

use std::time::Duration;

/// How long an agent's call waits for the action before it, or for the page to load, before it gives up. A load or
/// another action ends by itself, so the call waits instead of failing; parallel calls then run one after another.
pub const WAIT: Duration = Duration::from_secs(30);

/// Why an agent's action may not start on a tab now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The tab does not allow agent control. Only the person changes that, so the call does not wait for it.
    NotAllowed,
    /// The page is loading, and the action does not move the page.
    Loading,
    /// Another action runs on the tab.
    Busy,
}

impl Refused {
    /// Whether the call waits and tries again: a load or another action ends by itself.
    pub fn waits(self) -> bool {
        !matches!(self, Refused::NotAllowed)
    }

    /// What the agent hears, after [`WAIT`] for a refusal that waits.
    pub fn message(self) -> &'static str {
        match self {
            Refused::NotAllowed => "Open this session's Browser tab and enable agent control first.",
            Refused::Loading => "The website is still loading after 30 seconds. Try again shortly.",
            Refused::Busy => "Another browser action still runs after 30 seconds. Try again when it ends.",
        }
    }
}

/// The actions an agent may run while a tab is loading: those that move the page.
pub fn runs_while_loading(action: &str) -> bool {
    matches!(
        action,
        "browser_open" | "browser_back" | "browser_forward" | "browser_reload"
    )
}

/// Whether an agent's tool `action` may start on a tab: it allows agent control, it is not loading (unless the action
/// moves the page), and no other action runs on it. A refusal that [`Refused::waits`] means: try again soon.
pub fn may_begin(allowed: bool, loading: bool, busy: bool, action: &str) -> Result<(), Refused> {
    if !allowed {
        return Err(Refused::NotAllowed);
    }
    if loading && !runs_while_loading(action) {
        return Err(Refused::Loading);
    }
    if busy {
        return Err(Refused::Busy);
    }
    Ok(())
}

/// The control bar's words: who has the browser now.
pub fn line(agent: &str, allowed: bool, activity: Option<&str>) -> String {
    if !allowed {
        return "You have the browser".into();
    }
    if activity.is_some() {
        format!("{agent} is using the browser")
    } else {
        format!("{agent} can use the browser")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loading_only_allows_navigation_and_one_action_at_a_time() {
        assert_eq!(may_begin(false, false, false, "browser_read"), Err(Refused::NotAllowed));
        assert_eq!(may_begin(true, true, false, "browser_read"), Err(Refused::Loading));
        assert!(may_begin(true, true, false, "browser_open").is_ok());
        assert_eq!(may_begin(true, false, true, "browser_read"), Err(Refused::Busy));
        assert!(may_begin(true, false, false, "browser_click").is_ok());
    }

    #[test]
    fn a_load_or_another_action_waits_but_agent_control_does_not() {
        assert!(Refused::Loading.waits() && Refused::Busy.waits());
        assert!(!Refused::NotAllowed.waits(), "only the person allows agent control");
    }

    #[test]
    fn the_control_bar_says_who_has_the_browser() {
        assert_eq!(line("Claude Code", false, None), "You have the browser");
        assert_eq!(line("Claude Code", true, None), "Claude Code can use the browser");
        assert_eq!(
            line("Claude Code", true, Some("browser_read")),
            "Claude Code is using the browser"
        );
    }
}
