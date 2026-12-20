//! What Gateway's answers mean for a cloud machine's project memory: which path a session's memory call takes.
//!
//! Only the state route (`GET /v1/projects/{id}/memory`) can send a session to today's path ([`State::Absent`],
//! [`State::Off`]). A note route's answer can deny or reset, never route a call to the legacy path.

/// The project's memory as the state route answered it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// Memory is on and this machine's session may read it.
    Synced,
    /// No memory route here: an older Gateway, or its flag is off. Today's path.
    Absent,
    /// The project's memory switch is off. Gateway keeps the notes. Today's path, after a purge of the cache.
    Off,
    /// This machine's session may no longer read the project's memory. Purge, then refuse.
    Denied,
    /// No answer that settles it. Refuse, retryably. Never today's path.
    Unknown,
}

impl State {
    /// Whether a session's call takes today's path (the notes' copy, the app and the machine's queue).
    pub(crate) fn legacy(self) -> bool {
        matches!(self, Self::Absent | Self::Off)
    }

    /// Whether the project's cached notes and operation texts go.
    pub(crate) fn purges(self) -> bool {
        matches!(self, Self::Off | Self::Denied)
    }
}

/// The error codes of a 404 that means "no such route", as Gateway answers an unknown path and as projects that are
/// off for the organization answer: `{"error":{"type":"not_found","code":"not_found",...}}`. A memory route answers
/// `project_not_found` for a project this caller can't see.
const ABSENT_404: &str = "not_found";
/// The error code of the 405 the module route answers for the state route's path when no memory route is mounted.
const ABSENT_405: &str = "method_not_allowed";

/// The state route's answer, from its status and its error code. Only Gateway's own bodies for a missing route count:
/// a bare 404 or 405 (a proxy's, say) settles nothing.
pub(crate) fn state(status: u16, code: Option<&str>) -> State {
    match (status, code) {
        (200, _) => State::Synced,
        (405, Some(ABSENT_405)) | (404, Some(ABSENT_404)) => State::Absent,
        (409, Some("project_memory_off")) => State::Off,
        _ => denied(status, code).unwrap_or(State::Unknown),
    }
}

/// [`State::Denied`] when any memory route's answer says this session lost the project's memory. A route the machine's
/// token may not call (`machine_token_scope`) is denied too: trying again never changes it (D97).
pub(crate) fn denied(status: u16, code: Option<&str>) -> Option<State> {
    match (status, code) {
        (404, Some("project_not_found"))
        | (403, Some("memory_read_forbidden" | "memory_project_scope" | "machine_token_scope")) => Some(State::Denied),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_missing_route_or_an_off_switch_takes_todays_path() {
        // An older Gateway, or its flag off: the module route's 405 and the unknown path's 404.
        assert!(state(405, Some("method_not_allowed")).legacy());
        assert!(state(404, Some("not_found")).legacy());
        // A bare 404 or 405, with no Gateway body, settles nothing.
        assert_eq!(state(404, None), State::Unknown);
        assert_eq!(state(405, None), State::Unknown);
        // The project's switch is off: today's path, and the cache goes.
        assert_eq!(state(409, Some("project_memory_off")), State::Off);
        assert!(State::Off.legacy() && State::Off.purges());

        // Lost access never falls back: the write would land somewhere the project can't see.
        for (status, code) in [
            (404, "project_not_found"),
            (403, "memory_read_forbidden"),
            (403, "memory_project_scope"),
            (403, "machine_token_scope"),
        ] {
            let decided = state(status, Some(code));
            assert_eq!(decided, State::Denied, "{status} {code}");
            assert!(!decided.legacy() && decided.purges());
        }
        // Anything unexpected waits for a real answer.
        for (status, code) in [
            (500, None),
            (503, None),
            (401, None),
            (409, Some("other")),
            (404, Some("odd")),
        ] {
            assert_eq!(state(status, code), State::Unknown, "{status} {code:?}");
            assert!(!State::Unknown.legacy() && !State::Unknown.purges());
        }
        assert_eq!(state(200, None), State::Synced);
    }

    #[test]
    fn a_note_route_denies_but_never_routes_to_todays_path() {
        assert_eq!(denied(403, Some("memory_project_scope")), Some(State::Denied));
        assert_eq!(denied(404, Some("note_not_found")), None);
        assert_eq!(denied(405, None), None);
        assert_eq!(denied(409, Some("project_memory_off")), None);
    }
}
