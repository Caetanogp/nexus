use rusqlite::{Connection, params};

use super::{Store, sql};
use crate::Result;

pub(super) const SCHEMA: &str = "
create table if not exists grok_memory_rules (
    thread_id text primary key,
    native_id text not null
);
";

impl Store {
    pub(crate) fn has_grok_memory_rules(&self, thread: &str, native: &str) -> Result<bool> {
        self.db
            .query_row(
                "select exists(select 1 from grok_memory_rules where thread_id = ?1 and native_id = ?2)",
                params![thread, native],
                |row| row.get(0),
            )
            .map_err(sql)
    }

    pub(crate) fn save_grok_memory_rules(&self, thread: &str, native: &str, sent: bool) -> Result<()> {
        if !sent {
            return delete(&self.db, thread);
        }
        self.db
            .execute(
                "insert into grok_memory_rules (thread_id, native_id) values (?1, ?2)
             on conflict(thread_id) do update set native_id = excluded.native_id",
                params![thread, native],
            )
            .map_err(sql)?;
        Ok(())
    }
}

pub(super) fn delete(db: &Connection, thread: &str) -> Result<()> {
    db.execute("delete from grok_memory_rules where thread_id = ?1", [thread])
        .map_err(sql)?;
    Ok(())
}
