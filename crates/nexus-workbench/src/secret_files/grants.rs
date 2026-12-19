//! Run-owned files and the metadata the authenticated Desktop can read.
use super::SECRET_TTL;
use crate::app_socket::Grant;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const ACTIVE_FEATURE: &str = "active-secret-grants";
pub const SNAPSHOT: &str = "host_active_secrets";
pub const REVOKE: &str = "host_revoke_secrets";
pub const CHANGED: &str = "host:secrets_changed";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantId(pub(super) String);
impl GrantId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Active {
    pub id: GrantId,
    pub thread: String,
    pub name: String,
    pub remaining: Duration,
    pub removal_failed: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Revoke {
    pub thread: String,
    pub ids: Vec<GrantId>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Issued {
    pub path: PathBuf,
    pub id: GrantId,
}

struct File {
    owner: Grant,
    active: Active,
    path: PathBuf,
    created: Instant,
    server: bool,
}

#[derive(Default)]
pub struct Grants {
    files: Mutex<Vec<File>>,
}

impl Grants {
    pub fn issue(&self, base: &Path, owner: &Grant, name: &str, value: &str, server: bool) -> Result<Issued, String> {
        let mut files = self.files.lock().map_err(|_| "Secret requests are unavailable.")?;
        let write = if server { super::write_for_host } else { super::write };
        let path = write(base, &owner.thread, value)?;
        let id = GrantId(uuid::Uuid::new_v4().to_string());
        files.push(File {
            owner: owner.clone(),
            active: Active {
                id: id.clone(),
                name: name.into(),
                thread: owner.thread.clone(),
                remaining: SECRET_TTL,
                removal_failed: false,
            },
            path: path.clone(),
            created: Instant::now(),
            server,
        });
        Ok(Issued { path, id })
    }

    pub fn snapshot(&self, scope: &str, identity: &str) -> Vec<Active> {
        let files = self.files.lock().unwrap_or_else(|e| e.into_inner());
        files
            .iter()
            .filter(|f| f.owner.scope == scope && f.owner.sign_in == identity)
            .map(|f| {
                let mut active = f.active.clone();
                active.remaining = SECRET_TTL.saturating_sub(f.created.elapsed());
                active
            })
            .collect()
    }

    pub fn revoke(&self, scope: &str, identity: &str, request: &Revoke) -> Result<(), String> {
        self.revoke_where(|f| {
            f.owner.scope == scope
                && f.owner.sign_in == identity
                && f.owner.thread == request.thread
                && request.ids.contains(&f.active.id)
        })
        .map(|_| ())
    }

    pub fn end_run(&self, run: &str) -> bool {
        self.revoke_where(|f| f.owner.run == run)
            .map_or(true, |count| count > 0)
    }
    pub fn retire_previous(&self, scope: &str, identity: &str) {
        let _ = self.revoke_where(|f| f.owner.scope != scope || f.owner.sign_in != identity);
    }
    pub fn expire(&self, now: Instant) -> bool {
        self.revoke_where(|f| now.saturating_duration_since(f.created) >= SECRET_TTL)
            .map_or(true, |count| count > 0)
    }
    pub fn clear(&self) {
        let _ = self.revoke_where(|_| true);
    }
    pub fn discard(&self, path: &Path) -> bool {
        self.revoke_where(|f| f.path == path).map_or(true, |count| count > 0)
    }

    pub(super) fn release(&self, caller: &Grant, id: Option<&GrantId>) -> Result<usize, String> {
        self.revoke_where(|file| &file.owner == caller && id.is_none_or(|id| id == &file.active.id))
    }

    fn revoke_where(&self, matches: impl Fn(&File) -> bool) -> Result<usize, String> {
        let mut removed = 0;
        let mut files = self.files.lock().unwrap_or_else(|e| e.into_inner());
        let mut result = Ok(());
        files.retain_mut(|file| {
            if !matches(file) {
                return true;
            }
            if let Err(error) = std::fs::remove_file(&file.path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                eprintln!("Could not remove a secret file: {}", error.kind());
                file.active.removal_failed = true;
                result = Err("Nexus could not remove a secret file. Try again.".into());
                return true;
            }
            if file.server
                && let Some(dir) = file.path.parent()
            {
                let _ = std::fs::remove_dir(dir);
            }
            removed += 1;
            false
        });
        result.map(|()| removed)
    }
}
impl Drop for Grants {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn two_windows_revoking_the_same_snapshot_cannot_remove_a_later_delivery() {
        let base = tempfile::tempdir().expect("temporary directory");
        let grants = Grants::default();
        let owner = Grant {
            scope: "org".into(),
            sign_in: "me".into(),
            thread: "thread".into(),
            run: "run".into(),
        };
        let issue = || {
            grants
                .issue(base.path(), &owner, "key", "fixture", false)
                .expect("file")
                .path
        };
        let first = issue();
        let request = Revoke {
            thread: owner.thread.clone(),
            ids: grants.snapshot("org", "me").into_iter().map(|row| row.id).collect(),
        };
        let later = issue();
        std::thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| grants.revoke("org", "me", &request).expect("revoke"));
            }
        });
        assert!(!first.exists());
        assert!(later.is_file());
        grants.end_run(&owner.run);
        assert!(!later.exists());
    }

    #[test]
    fn duplicate_names_have_independent_ids_and_failed_removals_can_retry() {
        let base = tempfile::tempdir().expect("temporary directory");
        let grants = Grants::default();
        let owner = Grant {
            thread: "session".into(),
            run: "run".into(),
            scope: "org".into(),
            sign_in: "me".into(),
        };
        let issue = || {
            grants
                .issue(base.path(), &owner, "key", "fixture", false)
                .expect("write file")
                .path
        };
        let first = issue();
        let second = issue();
        let snapshot = || grants.snapshot("org", "me");
        let rows = snapshot();
        assert_ne!(rows[0].id, rows[1].id);
        assert!(
            !serde_json::to_string(&rows)
                .expect("serialize metadata")
                .contains("fixture")
        );
        assert!(grants.snapshot("org", "other").is_empty());
        let request = Revoke {
            thread: owner.thread.clone(),
            ids: vec![rows[0].id.clone()],
        };
        grants.revoke("other", "me", &request).expect("unrelated scope");
        assert!(first.is_file());
        std::fs::remove_file(&first).expect("remove fixture");
        std::fs::create_dir(&first).expect("make directory");
        assert!(grants.revoke("org", "me", &request).is_err());
        assert!(snapshot()[0].removal_failed);
        std::fs::remove_dir(&first).expect("remove directory");
        grants.revoke("org", "me", &request).expect("retry removal");
        assert_eq!(snapshot().len(), 1);
        assert!(second.is_file());
        grants.expire(Instant::now() + SECRET_TTL);
        assert!(!second.exists());
        assert!(snapshot().is_empty());
    }
}
