//! The Sessions tab's rules, as plain functions: which sessions it lists, their state, the filters and the sort.

use crate::host::SessionRow;

/// The sessions the page lists: each that holds something on this computer (its agent runs, or it has a worktree),
/// apart from subsessions, which their parent's row rolls up.
pub fn held(rows: &[SessionRow]) -> impl Iterator<Item = &SessionRow> {
    rows.iter().filter(move |row| {
        let top = row
            .parent
            .as_ref()
            .is_none_or(|parent| !rows.iter().any(|other| &other.id == parent));
        top && (row.live || row.branch.is_some())
    })
}

/// The sessions below `id`, each once, at any depth.
pub fn below<'a>(id: &str, rows: &'a [SessionRow]) -> Vec<&'a SessionRow> {
    let mut found: Vec<&SessionRow> = Vec::new();
    let mut frontier = vec![id.to_string()];
    while let Some(at) = frontier.pop() {
        for row in rows {
            if row.parent.as_deref() == Some(&at) && row.id != id && !found.iter().any(|seen| seen.id == row.id) {
                found.push(row);
                frontier.push(row.id.clone());
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, parent: Option<&str>, live: bool, branch: bool) -> SessionRow {
        SessionRow {
            id: id.into(),
            parent: parent.map(Into::into),
            live,
            branch: branch.then(|| format!("nexus/{id}")),
            ..SessionRow::default()
        }
    }

    #[test]
    fn the_list_holds_top_sessions_with_a_process_or_a_worktree() {
        let rows = vec![
            row("a", None, true, false),
            row("b", None, false, true),
            row("c", None, false, false),
            row("a1", Some("a"), true, true),
            // Its parent is gone from the list: it stands on its own.
            row("o", Some("gone"), true, false),
        ];
        let ids: Vec<&str> = held(&rows).map(|row| row.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "b", "o"]);
    }

    #[test]
    fn below_walks_every_depth_once() {
        let rows = vec![
            row("a", None, true, false),
            row("a1", Some("a"), true, false),
            row("a2", Some("a1"), true, false),
            row("b", None, true, false),
        ];
        let ids: Vec<&str> = below("a", &rows).iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, vec!["a1", "a2"]);
    }
}
