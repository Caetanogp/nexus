//! Moving through a Code session by keys: Mod+Alt+Up and Down step from prompt to prompt, Mod+Home goes to the top of
//! the session and Mod+End back to its latest. The moves are in the code-view crate (`nexus_desktop_code_view::nav`);
//! the app's view answers its [`NavView`] and picks the stops: the minimap's dots, so the keys and the rail agree.

pub(super) use nexus_desktop_code_view::nav::{
    NextPrompt, Outcome, PreviousPrompt, SessionLatest, SessionTop, loading_earlier,
};

#[cfg(test)]
pub(super) use nexus_desktop_code_view::prompt_stops::prompt_stops;

#[cfg(test)]
#[path = "code_nav_tests.rs"]
pub(super) mod tests;
