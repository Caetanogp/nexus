//! Which CLI runs on this computer still live, so the last one ends the computer's lease. Gateway keeps one lease for
//! each computer, and every CLI run of this computer leases as the CLI's device. A run that stops while another run
//! still lives leaves the lease on: the other run's session would read offline otherwise. The last run ends it.
//!
//! Each live run holds a lock on its own file in the CLI's link folder (`leasing/`). The system lets the lock go when
//! the process dies, so a crashed run never keeps the last run from ending the lease: its file is removed. A run that
//! publishes a lease also leaves `leasing/leased`, so the last run ends a lease that a run before it published.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// The folder of the runs' files, in the CLI's link folder.
const LEASING_DIR: &str = "leasing";
/// In that folder: a run published the computer's lease, and no run has ended it since.
const LEASED_FILE: &str = "leased";

/// One run's part in its computer's lease. Shared by the run's tries.
#[derive(Default)]
pub(super) struct Leasing {
    /// The runs' folder. None: the run shares no folder, and ends its own lease as the only run.
    dir: Option<PathBuf>,
    /// The run published its thread's lease since it started.
    leased: AtomicBool,
    /// The run's file, locked while the run lives.
    held: Mutex<Option<Held>>,
}

impl Leasing {
    /// A run that starts in the CLI's link folder `dir`: other runs that stop now leave the lease on.
    pub(super) fn start(dir: &Path) -> Leasing {
        let dir = dir.join(LEASING_DIR);
        let held = Held::take(&dir).ok();
        Leasing {
            dir: Some(dir),
            leased: AtomicBool::new(false),
            held: Mutex::new(held),
        }
    }

    /// The run published its thread's lease.
    pub(super) fn leased(&self) {
        self.leased.store(true, Ordering::SeqCst);
        if let Some(dir) = &self.dir {
            let _ = std::fs::write(dir.join(LEASED_FILE), b"");
        }
    }

    /// The run stops. Whether it ends the computer's lease: no other run still lives, and this run or one before it
    /// published the lease. Says so once.
    pub(super) fn last(&self) -> bool {
        let leased = self.leased.swap(false, Ordering::SeqCst);
        // Let this run's own lock go first, so only the other runs count.
        let held = self.held.lock().unwrap_or_else(|p| p.into_inner()).take();
        let Some(held) = held else {
            return leased;
        };
        held.release();
        let Some(dir) = &self.dir else {
            return leased;
        };
        if others(dir) {
            return false;
        }
        let before = std::fs::remove_file(dir.join(LEASED_FILE)).is_ok();
        leased || before
    }
}

/// A run's locked file.
struct Held {
    file: File,
    path: PathBuf,
}

impl Held {
    /// Creates and locks the file under a `new-` name that `others` skips, then names it `run-`: another run that
    /// stops never sees this run's file unlocked, so it never removes it as a dead run's file. The lock stays on the
    /// open file through the rename.
    fn take(dir: &Path) -> std::io::Result<Held> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        std::fs::create_dir_all(dir)?;
        let name = format!("{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst));
        let new = dir.join(format!("new-{name}"));
        let path = dir.join(format!("run-{name}"));
        let file = File::create(&new)?;
        let taken = file.lock().and_then(|()| std::fs::rename(&new, &path));
        if let Err(error) = taken {
            drop(file);
            let _ = std::fs::remove_file(&new);
            return Err(error);
        }
        Ok(Held { file, path })
    }

    /// Unlocks and closes the file before it is removed: Windows does not remove a file that is open.
    fn release(self) {
        let _ = self.file.unlock();
        drop(self.file);
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Whether another run in `dir` still holds its lock. The file of a run that died is removed.
fn others(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut others = false;
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with("run-") {
            continue;
        }
        let Ok(file) = File::open(entry.path()) else {
            continue;
        };
        match file.try_lock_shared() {
            Err(std::fs::TryLockError::WouldBlock) => others = true,
            Ok(()) => {
                let _ = file.unlock();
                drop(file);
                let _ = std::fs::remove_file(entry.path());
            }
            Err(std::fs::TryLockError::Error(_)) => {}
        }
    }
    others
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_live_run_ends_a_lease_any_run_published() {
        let dir = std::env::temp_dir().join(format!("nexus-leasing-{}", uuid::Uuid::new_v4()));
        let (one, two) = (Leasing::start(&dir), Leasing::start(&dir));
        one.leased();
        assert!(!one.last(), "the other run still lives");
        assert!(two.last(), "the last run ends the lease the first one published");
        assert!(!two.last(), "said once");

        let idle = Leasing::start(&dir);
        assert!(!idle.last(), "no run published a lease");

        // A run that died left its file, but no lock on it.
        let three = Leasing::start(&dir);
        std::fs::write(dir.join(LEASING_DIR).join("run-1-0"), b"").expect("a dead run's file");
        three.leased();
        assert!(three.last());
        assert!(!dir.join(LEASING_DIR).join("run-1-0").exists(), "removed");

        // A run that is still taking its file: not yet named `run-`, so a stopping run neither counts nor removes it.
        let four = Leasing::start(&dir);
        std::fs::write(dir.join(LEASING_DIR).join("new-2-0"), b"").expect("a starting run's file");
        four.leased();
        assert!(four.last());
        assert!(
            dir.join(LEASING_DIR).join("new-2-0").exists(),
            "left to the run that takes it"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
