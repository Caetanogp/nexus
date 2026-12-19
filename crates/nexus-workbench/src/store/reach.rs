//! What decides whether another session may reach a session that is not running (`linked::messages`): the account of
//! its last signed-in run, and the session that took over its work after a handoff.

use rusqlite::{OptionalExtension, params};

use super::{Reader, Store, sql};
use crate::Result;

impl Store {
    /// Session `id`'s run started under `identity`: it keeps that account once the run ends.
    pub(crate) fn set_owner_identity(&self, id: &str, identity: &str) -> Result<()> {
        self.db
            .execute(
                "update threads set owner_identity = ?2 where id = ?1",
                params![id, identity],
            )
            .map(drop)
            .map_err(sql)
    }
}

impl Reader {
    /// The account of session `id`'s last signed-in run in `scope`. None for a session that never ran signed in, or
    /// ran before Nexus kept it.
    pub(crate) fn owner_identity(&self, id: &str, scope: &str) -> Result<Option<String>> {
        self.with(|db| {
            db.query_row(
                "select owner_identity from threads where id = ?1 and scope = ?2",
                [id, scope],
                |row| row.get(0),
            )
            .optional()
            .map(Option::flatten)
            .map_err(sql)
        })
    }

    /// The session in `scope` that carries on session `id`'s work: the nearest one not archived down its chain of
    /// handoffs.
    pub(crate) fn successor(&self, id: &str, scope: &str) -> Result<Option<String>> {
        self.with(|db| {
            db.query_row(
                "with recursive chain(id, archived, depth) as (
                   select id, archived, 1 from threads
                   where scope = ?2 and json_extract(handoff_from, '$.threadId') = ?1
                   union all
                   select t.id, t.archived, c.depth + 1 from threads t
                   join chain c on json_extract(t.handoff_from, '$.threadId') = c.id
                   where t.scope = ?2 and c.depth < 32
                 )
                 select id from chain where archived = 0 order by depth limit 1",
                [id, scope],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::HandoffFrom;

    #[test]
    fn a_chain_of_handoffs_ends_at_the_session_still_open() -> Result<()> {
        let store = Store::in_memory()?;
        let reader = store.reader();
        for (n, archived) in [true, true, false].into_iter().enumerate() {
            let mut record = crate::store::tests::record(&format!("t_{n}"), "s");
            record.summary.archived = archived;
            record.summary.handoff_from = n.checked_sub(1).map(|from| HandoffFrom {
                thread_id: format!("t_{from}"),
                title: String::new(),
                agent: record.summary.agent,
            });
            store.insert_thread(&record)?;
        }
        assert_eq!(
            reader.successor("t_0", "s")?.as_deref(),
            Some("t_2"),
            "past the archived t_1"
        );
        assert_eq!(reader.successor("t_0", "other")?, None, "never across scopes");
        assert_eq!(reader.successor("t_2", "s")?, None);
        assert_eq!(reader.owner_identity("t_0", "s")?, None, "no run stored one");
        store.set_owner_identity("t_0", "person-a")?;
        assert_eq!(reader.owner_identity("t_0", "s")?.as_deref(), Some("person-a"));
        assert_eq!(reader.owner_identity("t_0", "other")?, None);
        Ok(())
    }
}
