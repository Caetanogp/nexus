//! The one id a cloud session has on its machine (`t_…`). A cloud session also goes by Gateway's id (`cs_…`), its
//! machine's id and, while this window starts it, its draft's. Gateway's history and the machine's store know only
//! `t_…`: a read or a send by another id finds an empty session. Every lookup of `t_…` goes through [`own_thread`].

/// Session `t_…` of a cloud machine: as this device saved it, else as Gateway's row names it, else the machine's only
/// session with no parent once the machine is listed (`listed`: each of its sessions' id, and whether it has no
/// parent). None while nothing names it yet.
pub(super) fn own_thread<'a>(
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
    use super::own_thread;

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
    }

    #[test]
    fn a_machine_with_no_root_session_or_several_names_none() {
        assert_eq!(own_thread(None, None, [("t_child", false)]), None);
        assert_eq!(own_thread(None, None, [("t_a", true), ("t_b", true)]), None);
    }
}
