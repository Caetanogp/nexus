//! Per-session answers from the store, read once per store change instead of once per frame.
use std::{cell::RefCell, collections::HashMap};

use nexus_workbench::store::Store;

use super::SessionFolder;

/// Sessions remembered at one store version in each map. More than this starts that map again.
const KEPT: usize = 64;

/// What the store said at one `data_version`.
#[derive(Default)]
struct Seen {
    version: i64,
    /// [`super::CodeStore::is_local_session`].
    local: HashMap<String, bool>,
    /// [`super::CodeStore::local_source`].
    sources: HashMap<String, Option<SessionFolder>>,
}

/// Memoizes per-session reads on the store's `data_version`.
///
/// Only a persistent, read-only store memoizes. Its connection never writes, so each write is another connection's
/// commit, and that moves the version. An in-memory store's readers can see a write before it commits
/// (`read_uncommitted`), so they read each time.
pub(super) struct SourceMemo {
    on: bool,
    seen: RefCell<Option<Seen>>,
}

impl SourceMemo {
    pub(super) fn new(store: &Store) -> Self {
        Self {
            on: store.persistent() && store.read_only(),
            seen: RefCell::default(),
        }
    }

    #[cfg(test)]
    pub(super) fn off() -> Self {
        Self {
            on: false,
            seen: RefCell::default(),
        }
    }

    pub(super) fn clear(&self) {
        self.seen.borrow_mut().take();
    }

    pub(super) fn local(&self, store: &Store, session: &str, read: impl FnOnce() -> bool) -> bool {
        self.remember(store, session, |seen| &mut seen.local, read)
    }

    pub(super) fn source(
        &self,
        store: &Store,
        session: &str,
        read: impl FnOnce() -> Option<SessionFolder>,
    ) -> Option<SessionFolder> {
        self.remember(store, session, |seen| &mut seen.sources, read)
    }

    /// `read` at the store's current version: the remembered answer when it was read at that version.
    fn remember<T: Clone>(
        &self,
        store: &Store,
        session: &str,
        map: fn(&mut Seen) -> &mut HashMap<String, T>,
        read: impl FnOnce() -> T,
    ) -> T {
        if !self.on {
            return read();
        }
        // The version is read before the rows. A commit in between is remembered under the older version, so the
        // next call reads again.
        let Ok(version) = store.data_version() else {
            return read();
        };
        if let Some(seen) = self.seen.borrow_mut().as_mut()
            && seen.version == version
            && let Some(answer) = map(seen).get(session)
        {
            return answer.clone();
        }
        // No borrow is held here: `read` may ask this memo for another answer.
        let answer = read();
        let mut seen = self.seen.borrow_mut();
        if seen.as_ref().is_none_or(|seen| seen.version != version) {
            *seen = Some(Seen {
                version,
                ..Seen::default()
            });
        }
        let answers = map(seen.as_mut().expect("set above"));
        if answers.len() >= KEPT {
            answers.clear();
        }
        answers.insert(session.to_string(), answer.clone());
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn counted(memo: &SourceMemo, store: &Store, reads: &Cell<usize>) -> bool {
        memo.local(store, "session", || {
            reads.set(reads.get() + 1);
            true
        })
    }

    #[test]
    fn a_read_only_file_store_reads_again_only_after_another_connection_commits() {
        let dir = std::env::temp_dir().join(format!("nexus-source-memo-{}", uuid::Uuid::new_v4()));
        let path = dir.join("workbench.sqlite3");
        let writer = Store::open(&path).expect("writer");
        let reader = Store::open_reading(&path).expect("reader");
        let memo = SourceMemo::new(&reader);
        let reads = Cell::new(0);
        counted(&memo, &reader, &reads);
        counted(&memo, &reader, &reads);
        assert_eq!(reads.get(), 1, "the second answer is remembered");
        writer
            .add_project(&dir, nexus_workbench::now_ms())
            .expect("a commit by another connection");
        counted(&memo, &reader, &reads);
        assert_eq!(reads.get(), 2, "a commit moves the version");
        memo.clear();
        counted(&memo, &reader, &reads);
        assert_eq!(reads.get(), 3, "a clear forgets");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_in_memory_store_reads_each_time() {
        let store = Store::in_memory().expect("in memory");
        let reading = store.reading().expect("its reader");
        let memo = SourceMemo::new(&reading);
        let reads = Cell::new(0);
        counted(&memo, &reading, &reads);
        counted(&memo, &reading, &reads);
        assert_eq!(reads.get(), 2);
    }

    #[test]
    fn a_writing_store_reads_each_time() {
        let dir = std::env::temp_dir().join(format!("nexus-source-memo-{}", uuid::Uuid::new_v4()));
        let writer = Store::open(&dir.join("workbench.sqlite3")).expect("writer");
        let memo = SourceMemo::new(&writer);
        let reads = Cell::new(0);
        counted(&memo, &writer, &reads);
        counted(&memo, &writer, &reads);
        assert_eq!(reads.get(), 2, "its own writes would not move its version");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
