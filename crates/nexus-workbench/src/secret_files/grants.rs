//! Tracks delivered files separately from unanswered consent requests.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use super::{SECRET_TTL, remove};

struct Grant {
    run: String,
    path: PathBuf,
    created: Instant,
    cleanup: fn(&Path),
}

/// Files owned by one session runner. Each file belongs to the run that requested it.
#[derive(Default)]
pub struct Grants {
    files: Mutex<Vec<Grant>>,
}

impl Grants {
    /// Register the file before returning its path to the caller.
    pub fn provide(&self, base: &Path, thread: &str, run: &str, value: &str) -> Result<PathBuf, String> {
        self.register(base, thread, run, value, remove)
    }

    /// Standalone servers have no mounted session folder to preserve.
    pub fn provide_on_server(&self, base: &Path, thread: &str, run: &str, value: &str) -> Result<PathBuf, String> {
        self.register(base, thread, run, value, super::remove_from_host)
    }

    fn register(
        &self,
        base: &Path,
        thread: &str,
        run: &str,
        value: &str,
        cleanup: fn(&Path),
    ) -> Result<PathBuf, String> {
        let mut files = self.files.lock().map_err(|_| "Secret requests are unavailable.")?;
        let path = super::write_with_cleanup(base, thread, value, cleanup)?;
        files.push(Grant {
            run: run.to_owned(),
            path: path.clone(),
            created: Instant::now(),
            cleanup,
        });
        Ok(path)
    }

    pub fn end_run(&self, run: &str) {
        self.revoke_where(|grant| grant.run == run);
    }

    pub fn expire(&self, now: Instant) {
        self.revoke_where(|grant| now.saturating_duration_since(grant.created) >= SECRET_TTL);
    }

    pub fn clear(&self) {
        self.revoke_where(|_| true);
    }

    pub fn discard(&self, path: &Path) {
        self.revoke_where(|grant| grant.path == path);
    }

    fn revoke_where(&self, matches: impl Fn(&Grant) -> bool) {
        let mut files = self.files.lock().unwrap_or_else(|error| error.into_inner());
        files.retain(|grant| {
            if matches(grant) {
                (grant.cleanup)(&grant.path);
                return false;
            }
            true
        });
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
    fn discarding_one_delivery_keeps_its_sibling_until_shutdown() {
        let base = tempfile::tempdir().expect("temp dir");
        let grants = Grants::default();
        let first = grants
            .provide(base.path(), "session", "run", "first")
            .expect("first delivery");
        let second = grants
            .provide(base.path(), "session", "run", "second")
            .expect("second delivery");
        grants.discard(&first);
        grants.discard(&first);
        assert!(!first.exists());
        assert!(second.is_file());
        drop(grants);
        assert!(!second.exists());
    }
}
