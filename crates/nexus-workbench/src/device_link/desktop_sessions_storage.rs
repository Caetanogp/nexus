//! The sessions `nexus devices serve` started under the desktop app's computer while the app was away
//! (`device_link/desktop_sessions.rs`): by local thread, the desktop's computer id.

use rusqlite::{OptionalExtension, params};

use super::{Result, Store, sql};

pub(super) const SCHEMA: &str = "
create table if not exists desktop_sessions (
  local text primary key, computer_id text not null
);
";

impl Store {
    /// Keeps that the session `local` was started under the desktop app's computer `computer_id`.
    pub(crate) fn mark_desktop_session(&self, local: &str, computer_id: &str) -> Result<()> {
        self.db
            .execute(
                "insert into desktop_sessions(local,computer_id) values(?1,?2)
                 on conflict(local) do update set computer_id=excluded.computer_id",
                params![local, computer_id],
            )
            .map(|_| ())
            .map_err(sql)
    }

    /// The desktop app's computer the session `local` was started under. None for a session of this computer.
    pub(crate) fn desktop_session(&self, local: &str) -> Result<Option<String>> {
        self.db
            .query_row(
                "select computer_id from desktop_sessions where local=?1",
                params![local],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql)
    }

    /// Every session started under the desktop app's computer `computer_id`.
    pub(crate) fn desktop_sessions(&self, computer_id: &str) -> Result<Vec<String>> {
        let mut query = self
            .db
            .prepare("select local from desktop_sessions where computer_id=?1 order by rowid")
            .map_err(sql)?;
        let rows = query.query_map(params![computer_id], |row| row.get(0)).map_err(sql)?;
        rows.collect::<rusqlite::Result<_>>().map_err(sql)
    }
}
