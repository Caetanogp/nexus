//! The branches each session's agent pushed (pushed_branches.rs), kept so the pull request watch can look up their
//! pull requests from another process: the desktop app reads the store its background service holds.

use rusqlite::params;

use super::{Store, sql};
use crate::Result;
use crate::pushed_branches::PushedBranch;

impl Store {
    /// Saves a branch the session pushed at `at`. A branch pushed again keeps its first time.
    pub(crate) fn add_pushed_branch(&self, thread_id: &str, branch: &PushedBranch, at: i64) -> Result<()> {
        self.db
            .execute(
                "insert into pushed_branches (thread_id, host, repository, branch, at) values (?1, ?2, ?3, ?4, ?5)
                 on conflict do nothing",
                params![thread_id, branch.host, branch.repository, branch.branch, at],
            )
            .map(drop)
            .map_err(sql)
    }

    /// The branches the session pushed, with when each was first pushed, oldest first.
    pub fn pushed_branches(&self, thread_id: &str) -> Result<Vec<(PushedBranch, i64)>> {
        let mut query = self
            .db
            .prepare_cached(
                "select host, repository, branch, at from pushed_branches where thread_id = ?1 order by at, branch",
            )
            .map_err(sql)?;
        let rows = query
            .query_map([thread_id], |row| {
                Ok((
                    PushedBranch {
                        host: row.get(0)?,
                        repository: row.get(1)?,
                        branch: row.get(2)?,
                    },
                    row.get(3)?,
                ))
            })
            .map_err(sql)?;
        rows.collect::<rusqlite::Result<_>>().map_err(sql)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_keeps_each_branch_it_pushed_once() -> Result<()> {
        let store = Store::in_memory()?;
        let branch = |name: &str| PushedBranch {
            host: "github.com".into(),
            repository: "o/r".into(),
            branch: name.into(),
        };
        store.add_pushed_branch("t1", &branch("b"), 20)?;
        store.add_pushed_branch("t1", &branch("a"), 10)?;
        store.add_pushed_branch("t1", &branch("a"), 30)?;
        store.add_pushed_branch("t2", &branch("c"), 5)?;
        assert_eq!(store.pushed_branches("t1")?, [(branch("a"), 10), (branch("b"), 20)]);
        assert!(store.pushed_branches("t3")?.is_empty());
        Ok(())
    }
}
