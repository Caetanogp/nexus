//! Move a session ledger key to a new name, for an organization that renamed its handle.
//!
//! Desktop keys its sessions by `<gateway>|<org handle>` ([`crate::session_scope`]). A handle can change. Without a
//! move, the sessions of the old key stay on disk but no longer show. [`rename`] moves every row of the old key in one
//! transaction, in every built-in table that has a `scope` column. Local ACP moves with its approvals.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

/// How long a move waits for another writer (a running session) before it gives up until the next sign-in.
const BUSY: Duration = Duration::from_secs(10);

/// How many rows moved, and how many stayed because the new key already had the same row.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Moved {
    pub rows: usize,
    pub kept: usize,
}

/// Move built-in rows of scope `from` to scope `to` in the store at `path`, in one transaction.
///
/// A row whose key already exists under `to` stays under `from` (`kept`): the new key's row wins. A second run moves
/// nothing more. A store that does not exist yet has nothing to move.
pub fn rename(path: &Path, from: &str, to: &str) -> rusqlite::Result<Moved> {
    if from == to || !path.exists() {
        return Ok(Moved::default());
    }
    let mut db = Connection::open(path)?;
    db.busy_timeout(BUSY)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut moved = Moved::default();
    for table in scoped_tables(&tx)? {
        let quoted = table.replace('"', "\"\"");
        moved.rows += tx.execute(
            &format!("update or ignore \"{quoted}\" set scope = ?2 where scope = ?1"),
            [from, to],
        )?;
        moved.kept += tx.query_row(
            &format!("select count(*) from \"{quoted}\" where scope = ?1"),
            [from],
            |row| row.get::<_, i64>(0),
        )? as usize;
    }
    tx.commit()?;
    Ok(moved)
}

/// The scopes of the sessions in the store at `path` that start with `prefix`, such as `<gateway>|`. No store is none.
pub fn scopes_with_prefix(path: &Path, prefix: &str) -> rusqlite::Result<BTreeSet<String>> {
    if !path.exists() {
        return Ok(BTreeSet::new());
    }
    let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(BUSY)?;
    let has_threads = db
        .query_row(
            "select 1 from sqlite_master where type = 'table' and name = 'threads'",
            [],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if !has_threads {
        return Ok(BTreeSet::new());
    }
    let mut statement = db.prepare("select distinct scope from threads where substr(scope, 1, length(?1)) = ?1")?;
    let scopes = statement.query_map([prefix], |row| row.get::<_, String>(0))?;
    scopes.collect()
}

/// The ordinary tables with a `scope` column.
fn scoped_tables(db: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.prepare(
        "select m.name from sqlite_master m join pragma_table_info(m.name) c
         where m.type = 'table' and m.sql not like 'create virtual%' and c.name = 'scope'
           and m.name <> 'custom_threads'",
    )?;
    let tables = statement.query_map([], |row| row.get::<_, String>(0))?;
    tables.collect()
}

#[cfg(test)]
#[path = "scope_rename_tests.rs"]
mod tests;
