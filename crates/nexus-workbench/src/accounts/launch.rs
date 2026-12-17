use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;

use super::{Result, valid_id};
use crate::event::SessionAgent;

/// A shared lock keeps the selected profile in place until startup completes.
pub(crate) struct LaunchLock(File);

impl Drop for LaunchLock {
    fn drop(&mut self) {
        // A child can briefly inherit the descriptor before exec.
        let _ = self.0.unlock();
    }
}

fn lock_file(root: &Path, agent: SessionAgent, id: &str) -> Result<File> {
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join(agent.as_str()).join(format!("{id}.launch-lock")))
        .map_err(|_| "Could not open the account's launch lock.".into())
}

pub(crate) fn hold(root: &Path, agent: SessionAgent, id: &str) -> Result<LaunchLock> {
    if !valid_id(id) {
        return Err("That account cannot be selected for a local launch.".into());
    }
    let file = lock_file(root, agent, id)?;
    file.try_lock_shared()
        .map_err(|_| "That account is unavailable for launch.".to_string())?;
    Ok(LaunchLock(file))
}

pub(super) fn for_removal(root: &Path, agent: SessionAgent, id: &str) -> Result<LaunchLock> {
    let file = lock_file(root, agent, id)?;
    match file.try_lock() {
        Ok(()) => Ok(LaunchLock(file)),
        Err(TryLockError::WouldBlock) => {
            Err("A session is starting with this account. Try removing it again after startup.".into())
        }
        Err(TryLockError::Error(_)) => Err("Could not lock the account for removal.".into()),
    }
}
