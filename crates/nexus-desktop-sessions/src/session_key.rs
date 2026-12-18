//! A Code session's key, parsed once where an id comes in: a view, a row, a notification, a menu.
//!
//! A cloud session goes by several ids: Gateway's (`cs_…`), its own on its machine (`t_…`), its machine's, and its
//! draft's while a window starts it. Its machine and Gateway's history know only its own. A read or a send by
//! another id finds no such session there, and an id no machine knows falls back to this computer. So an id becomes
//! a [`SessionKey`] first, as `Agent::parse` does for agent ids. Only a [`SessionKey::Routed`] key gives a
//! [`Route`], and a message goes only to a [`Route`] (`Runs::send`).

/// What the app knows about an id when it parses it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Known<'a> {
    /// A list read has a session by this id: this computer's store, a server's or a cloud machine's.
    pub listed: bool,
    /// The cloud machine that holds the id, by Gateway's id or the session's own.
    pub cloud: Option<Hold<'a>>,
    /// The machine the machines send this id to now (`Machines::machine_of`). None: this computer.
    pub routed: Option<&'a str>,
}

/// A cloud machine that holds a session.
#[derive(Clone, Copy, Debug)]
pub struct Hold<'a> {
    pub machine: &'a str,
    /// The session's own id there, as [`own_thread`] finds it. None while nothing names it yet.
    pub own: Option<&'a str>,
    /// The machines send `own` to this machine now (`Machines::machine_of`).
    pub own_routed: bool,
}

/// A session, as the app can reach it now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionKey {
    /// Reads and sends go to the route.
    Routed(Route),
    /// A cloud session that its machine cannot be asked about yet: known by Gateway's id, or by its own before the
    /// machines route it. Nothing is read or sent until a later parse routes it.
    Opening {
        id: String,
        machine: String,
        /// Its own id, once known.
        own: Option<String>,
    },
}

/// Where a session's reads and sends go: its id there, and its machine (None: this computer). Only
/// [`SessionKey::parse`] makes one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    thread: String,
    machine: Option<String>,
}

impl Route {
    /// The session's id where it runs.
    pub fn thread(&self) -> &str {
        &self.thread
    }

    /// The server or cloud machine it runs on; None: this computer.
    pub fn machine(&self) -> Option<&str> {
        self.machine.as_deref()
    }
}

impl SessionKey {
    /// Session `id`, with what the app knows about it now. A cloud session routes by its own id only, whichever id
    /// named it: Gateway's id reaches no session on the machine.
    pub fn parse(id: &str, known: Known<'_>) -> SessionKey {
        let route = |thread: &str, machine: Option<&str>| {
            SessionKey::Routed(Route {
                thread: thread.to_string(),
                machine: machine.map(str::to_string),
            })
        };
        if known.listed {
            return route(id, known.routed);
        }
        match known.cloud {
            Some(Hold {
                machine,
                own: Some(own),
                own_routed: true,
            }) => route(own, Some(machine)),
            Some(hold) => SessionKey::Opening {
                id: id.to_string(),
                machine: hold.machine.to_string(),
                own: hold.own.map(str::to_string),
            },
            None => route(id, known.routed),
        }
    }

    /// Where its reads and sends go; None while it is [`SessionKey::Opening`].
    pub fn route(&self) -> Option<&Route> {
        match self {
            SessionKey::Routed(route) => Some(route),
            SessionKey::Opening { .. } => None,
        }
    }

    /// The id that names the session from now on: its own on its machine once known, else the one parsed.
    pub fn id(&self) -> &str {
        match self {
            SessionKey::Routed(route) => route.thread(),
            SessionKey::Opening { id, own, .. } => own.as_deref().unwrap_or(id),
        }
    }
}

/// Session `t_…` of a cloud machine: as this device saved it, else as Gateway's row names it, else the machine's only
/// session with no parent once the machine is listed (`listed`: each of its sessions' id, and whether it has no
/// parent). None while nothing names it yet.
pub fn own_thread<'a>(
    saved: Option<&'a str>,
    gateway: Option<&'a str>,
    listed: impl IntoIterator<Item = (&'a str, bool)>,
) -> Option<&'a str> {
    let known = |id: &&str| !id.trim().is_empty();
    saved.filter(known).or_else(|| gateway.filter(known)).or_else(|| {
        let mut roots = listed.into_iter().filter(|(_, root)| *root).map(|(id, _)| id);
        match (roots.next(), roots.next()) {
            (Some(only), None) => Some(only),
            _ => None,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cloud<'a>(own: Option<&'a str>, own_routed: bool) -> Known<'a> {
        Known {
            cloud: Some(Hold {
                machine: "cm_1",
                own,
                own_routed,
            }),
            // The machines send Gateway's id to its machine too, which knows no session by it.
            routed: Some("cm_1"),
            ..Known::default()
        }
    }

    #[test]
    fn a_cloud_session_routes_only_by_its_own_id_once_its_machine_does() {
        // Before the machines route its own id, a send by it would fall back to this computer.
        for id in ["cs_1", "t_1"] {
            let opening = SessionKey::parse(id, cloud(Some("t_1"), false));
            assert_eq!((opening.route(), opening.id()), (None, "t_1"), "{id}");
        }
        // Then either id routes by its own.
        for id in ["cs_1", "t_1"] {
            let routed = SessionKey::parse(id, cloud(Some("t_1"), true));
            let route = routed.route().expect("routed");
            assert_eq!((route.thread(), route.machine()), ("t_1", Some("cm_1")), "{id}");
        }
    }

    #[test]
    fn an_unknown_own_id_keeps_the_parsed_one_and_a_listed_id_routes() {
        let opening = SessionKey::parse("cs_1", cloud(None, false));
        assert_eq!((opening.route(), opening.id()), (None, "cs_1"));
        let listed = SessionKey::parse(
            "t_2",
            Known {
                listed: true,
                ..cloud(Some("t_1"), true)
            },
        );
        assert_eq!(
            listed.route().map(Route::thread),
            Some("t_2"),
            "a subsession on the machine"
        );
        let here = SessionKey::parse("local", Known::default());
        assert_eq!(here.route().map(Route::machine), Some(None));
    }

    #[test]
    fn the_saved_id_wins_then_gateways_then_the_machines_only_root_session() {
        let listed = [("t_listed", true), ("t_child", false)];
        assert_eq!(own_thread(Some("t_saved"), Some("t_row"), listed), Some("t_saved"));
        assert_eq!(own_thread(None, Some("t_row"), listed), Some("t_row"));
        assert_eq!(
            own_thread(Some(""), None, listed),
            Some("t_listed"),
            "an empty saved id names nothing"
        );
        assert_eq!(own_thread(None, None, [("t_child", false)]), None);
        assert_eq!(own_thread(None, None, [("t_a", true), ("t_b", true)]), None);
    }
}
