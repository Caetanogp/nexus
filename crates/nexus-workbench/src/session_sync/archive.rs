//! One archive on every device. A synced session archived on this computer is archived in Gateway, so the web app and
//! the person's other devices leave it out. One archived elsewhere (the web app, Nexus, another computer) is archived
//! here. The last archive both sides agreed on says which side changed since.
//!
//! One delete on every device too. Gateway leaves a deleted session out of its list, and keeps its deletion (410
//! `thread_deleted`). A session it does not list is asked about, a few each comparison, and deleted here when Gateway
//! kept its deletion. A session it never had (404) stays: its first upload may not have landed yet. Work only its
//! worktree holds does not stop the delete, and is not lost either: its uncommitted changes are first committed to its
//! branch, which the delete keeps. Gateway, not a trusted device, says the session was deleted, so nothing it says
//! removes work. A change the commit cannot take keeps the session until the next comparison.

use std::path::PathBuf;
use std::time::Duration;

use crate::{ThreadPatch, Workbench};

/// How often this computer compares archives with Gateway.
pub(super) const ARCHIVE_INTERVAL: Duration = Duration::from_secs(60);

/// How many unlisted sessions one comparison asks Gateway about, one request each. The rest wait for the next one.
pub(super) const DELETION_PROBES: usize = 8;

/// Why a delete refused that a delete from another device overrides: work only this computer's worktree holds.
fn kept_work(reason: &str) -> bool {
    reason == crate::git::WORKTREE_UNCOMMITTED || reason == crate::git::WORKTREE_UNPUSHED
}

/// The commit that keeps a worktree's uncommitted changes on its branch when its session is deleted elsewhere.
pub(super) const SAVED: &str = "Uncommitted changes, kept when this session was deleted on another device";

/// One synced session, as [`crate::store::Store::sync_archives`] reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub local: String,
    pub sync_id: String,
    pub here: bool,
    pub agreed: Option<bool>,
    pub side_chat: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    /// Both sides hold the archive they last agreed on.
    Nothing,
    /// Both sides hold `value`: record it as agreed.
    Agree(bool),
    /// Gateway changed: set `value` here.
    Pull(bool),
    /// This computer changed: set `value` in Gateway.
    Push(bool),
}

/// What to do for one session: `here` and `there` are its archive on this computer and in Gateway, `agreed` the last
/// archive both held. With one flag, when the two sides differ, exactly one of them still holds the agreed value: the
/// other one changed. Before a first agreement an archive on either side wins, so a session archived before this
/// computer compared archives stays archived.
pub(super) fn step(here: bool, there: bool, agreed: Option<bool>) -> Step {
    match agreed {
        _ if here == there && agreed == Some(here) => Step::Nothing,
        _ if here == there => Step::Agree(here),
        None => {
            if there {
                Step::Pull(true)
            } else {
                Step::Push(true)
            }
        }
        Some(agreed) if here != agreed => Step::Push(here),
        Some(_) => Step::Pull(there),
    }
}

impl Workbench {
    /// One comparison of every synced session's archive with Gateway's. Returns how many sessions changed on either
    /// side. A Gateway that keeps no archive, or one that cannot be reached, changes nothing.
    pub async fn sync_archives_once(&self) -> usize {
        if !self.persistent() {
            return 0;
        }
        let Some(backend) = self.inner.host.session_sync() else {
            return 0;
        };
        if !backend.allow_local_cache() || !self.sync_current(backend.as_ref()) {
            return 0;
        }
        let Ok(Some(there)) = backend.archives().await else {
            return 0;
        };
        // The session server keeps a held session's archive, and its sealed copy is deleted on purpose: never here.
        // Read before the rows: a session given back to sealed sync may bind again under a new id.
        let held = self.held_sessions(backend.as_ref());
        let Ok(mut rows) = self.store().sync_archives(backend.identity()) else {
            return 0;
        };
        rows.retain(|row| !held.contains(&row.sync_id));
        self.keep_side_chats_private(backend.as_ref(), &rows, &there).await;
        let mut changed = 0;
        let mut unlisted = Vec::new();
        for row in rows {
            // A session Gateway does not list was deleted there, or is past the pages read: Gateway says which, below.
            let Some(&there) = there.get(&row.sync_id) else {
                unlisted.push(row);
                continue;
            };
            let (value, done) = match step(row.here, there, row.agreed) {
                Step::Nothing => continue,
                Step::Agree(value) => (value, false),
                Step::Push(value) => match backend.set_archived(&row.sync_id, value).await {
                    Ok(()) => (value, true),
                    Err(_) => continue,
                },
                // A running session is archived once it stops: the next comparison does it.
                Step::Pull(_) if self.is_live(&row.local) => continue,
                Step::Pull(value) => {
                    let patch = ThreadPatch {
                        archived: Some(value),
                        ..Default::default()
                    };
                    match self.update(&row.local, patch) {
                        Ok(_) => (value, true),
                        Err(_) => continue,
                    }
                }
            };
            // Unrecorded, the next comparison sees the same two sides agree and records it then.
            let _ = self.store().sync_archive_agreed(&row.local, value);
            changed += usize::from(done);
        }
        changed + self.pull_deletions(backend.as_ref(), unlisted).await
    }

    /// Makes private, once per process, each side chat Gateway lists: one uploaded before side chats turned private
    /// first may still be team-visible. A failure is tried again at the next comparison.
    async fn keep_side_chats_private(
        &self,
        backend: &dyn super::Backend,
        rows: &[Row],
        there: &std::collections::HashMap<String, bool>,
    ) {
        let pending: Vec<&str> = {
            let coordinator = self.inner.session_sync.lock().await;
            rows.iter()
                .filter(|row| row.side_chat && there.contains_key(&row.sync_id))
                .filter(|row| !coordinator.made_private.contains(&row.sync_id))
                .map(|row| row.sync_id.as_str())
                .collect()
        };
        for sync_id in pending {
            if backend.set_private(sync_id).await.is_ok() {
                let mut coordinator = self.inner.session_sync.lock().await;
                coordinator.made_private.insert(sync_id.to_string());
            }
        }
    }

    /// Deletes here the unlisted sessions that Gateway says the person deleted elsewhere. A running session waits until
    /// it stops, as an archive does. Returns how many changed here.
    async fn pull_deletions(&self, backend: &dyn super::Backend, unlisted: Vec<Row>) -> usize {
        let mut changed = 0;
        let unlisted = unlisted.into_iter().filter(|row| !self.is_live(&row.local));
        for row in unlisted.take(DELETION_PROBES) {
            if !matches!(backend.deleted(&row.sync_id).await, Ok(true)) {
                continue;
            }
            let deleted = match self.delete_thread(&row.local).await {
                Ok(_) => true,
                // Saved to the branch first, which a delete that discards keeps: no work is lost.
                Err(reason) if kept_work(&reason) => {
                    self.save_worktree(&row.local).await
                        && self.delete_thread_with_options(&row.local, true).await.is_ok()
                }
                // Anything else (an agent that would not stop): the next comparison tries again.
                Err(_) => false,
            };
            if deleted {
                self.forget_attachments(&row.local);
                changed += 1;
            }
        }
        changed
    }

    /// Commits every change in the session's worktree to its branch, as the person's git identity. False when a change
    /// is left over (a hook refused, git has no name or email, a submodule's own changes): the session then stays.
    // ponytail: a submodule's unpushed commits are not checked; they go with the worktree, as on a confirmed delete.
    async fn save_worktree(&self, thread: &str) -> bool {
        let worktree = self.record(thread).ok().and_then(|record| record.summary.worktree);
        let Some(dir) = worktree
            .filter(|worktree| !worktree.removed)
            .map(|worktree| PathBuf::from(worktree.path))
        else {
            return true;
        };
        tokio::task::spawn_blocking(move || {
            if !crate::git::is_worktree(&dir) {
                return true;
            }
            crate::git::commit_all(&dir, SAVED, false).is_ok()
                && crate::git::git(&dir, &["status", "--porcelain", "--ignore-submodules=none"])
                    .is_ok_and(|status| status.is_empty())
        })
        .await
        .unwrap_or(false)
    }

    /// The attached files of a session deleted here; a file that will not go stays, as on any delete.
    fn forget_attachments(&self, thread: &str) {
        if let Some(root) = self.attachments_root() {
            let _ = crate::attachments::remove(&root, thread);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Step, step};

    #[test]
    fn the_side_that_left_the_agreed_archive_wins() {
        // Agreed and unchanged.
        assert_eq!(step(false, false, Some(false)), Step::Nothing);
        assert_eq!(step(true, true, Some(true)), Step::Nothing);
        // Both sides reached the same archive.
        assert_eq!(step(true, true, Some(false)), Step::Agree(true));
        assert_eq!(step(false, false, None), Step::Agree(false));
        assert_eq!(step(true, true, None), Step::Agree(true));
        assert_eq!(step(false, false, Some(true)), Step::Agree(false));
        // Archived or brought back here.
        assert_eq!(step(true, false, Some(false)), Step::Push(true));
        assert_eq!(step(false, true, Some(true)), Step::Push(false));
        // Archived or brought back elsewhere.
        assert_eq!(step(false, true, Some(false)), Step::Pull(true));
        assert_eq!(step(true, false, Some(true)), Step::Pull(false));
        // Before a first agreement, an archive on either side wins.
        assert_eq!(step(true, false, None), Step::Push(true));
        assert_eq!(step(false, true, None), Step::Pull(true));
    }
}
