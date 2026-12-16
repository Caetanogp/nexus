//! Each project's Memory choice (`crate::memory_sharing`). No row: the project shares, as by default.

use nexus_agent_memory::Sharing;
use rusqlite::{OptionalExtension, params};

use super::{Result, Store, sql};

pub(super) const SCHEMA: &str = "
create table if not exists project_memory_sharing (
  project_id text primary key,
  sharing text not null,
  chosen_at integer not null
);
";

impl Store {
    /// The project's Memory choice: shared unless the person chose this repository only. A stored value this build
    /// does not know (a newer build's) keeps notes to the repository: it never widens what the person chose.
    pub fn memory_sharing(&self, project_id: &str) -> Result<Sharing> {
        Ok(self
            .memory_sharing_row(project_id)?
            .map_or(Sharing::Shared, |(value, _)| {
                Sharing::parse(&value).unwrap_or(Sharing::Repository)
            }))
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn memory_sharing_generation(&self, project_id: &str) -> Result<(Sharing, Option<i64>)> {
        let Some((value, generation)) = self.memory_sharing_row(project_id)? else {
            return Ok((Sharing::Shared, None));
        };
        let sharing = Sharing::parse(&value).ok_or("The project's memory policy is unknown to this build.")?;
        Ok((sharing, Some(generation)))
    }

    fn memory_sharing_row(&self, project_id: &str) -> Result<Option<(String, i64)>> {
        self.db
            .query_row(
                "select sharing, chosen_at from project_memory_sharing where project_id = ?1",
                [project_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(sql)
    }

    /// Keeps the person's choice.
    pub fn set_memory_sharing(&self, project_id: &str, sharing: Sharing) -> Result<()> {
        self.db
            .execute(
                "insert into project_memory_sharing (project_id, sharing, chosen_at) values (?1, ?2, ?3)
                 on conflict (project_id) do update set sharing = excluded.sharing,
                    chosen_at = max(project_memory_sharing.chosen_at + 1, excluded.chosen_at)
                 where project_memory_sharing.sharing != excluded.sharing",
                params![project_id, sharing.as_str(), crate::now_ms()],
            )
            .map_err(sql)?;
        Ok(())
    }

    /// Forgets it, with the project.
    pub(super) fn forget_memory_sharing(&self, project_id: &str) -> Result<()> {
        self.db
            .execute("delete from project_memory_sharing where project_id = ?1", [project_id])
            .map_err(sql)?;
        Ok(())
    }
}
