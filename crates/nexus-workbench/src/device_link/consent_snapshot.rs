//! The desktop app's consent, as its link host last wrote it to its link folder (`consent.json`): who may start
//! sessions on the desktop's computer, and in which projects. `nexus devices serve` reads it while it hosts the
//! desktop's computer (`away.rs`), so it admits a phone's request exactly as the desktop app would. The service never
//! writes it: consent stays an explicit yes made in the desktop app.
//!
//! The file is the desktop's account's and computer's only: a file of another account, another computer or another
//! version reads as no consent. It is owner-only, and each write replaces it whole.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::host::State;
use crate::computer::Info;
use crate::session_sync::{DeviceTrust, Identity};
use crate::{Result, Workbench};

/// The file in the desktop app's link folder.
pub(crate) const FILE: &str = "consent.json";
const VERSION: u8 = 1;
/// What a phone reads when the desktop app's consent cannot be read: it is the desktop's to give.
pub(crate) const UNREAD: &str = "Open the Nexus desktop app to start sessions on this computer from your phone.";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Snapshot {
    pub version: u8,
    pub scope: String,
    /// The account's person.
    pub owner: String,
    pub computer_id: String,
    pub generation: i64,
    /// The desktop's Remote control switch (`Store::control_enabled_in`).
    pub enabled: bool,
    /// Control is scoped to the granted phones.
    pub scoped: bool,
    pub granted: Vec<String>,
    pub revoked: Vec<String>,
    /// The projects a phone may start in.
    pub projects: Vec<Project>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Project {
    /// The desktop's id: the phone names the project by it.
    pub id: String,
    pub name: String,
    pub path: String,
    /// The project's start defaults as the desktop stores them (`Store::project_defaults`).
    pub defaults: Option<String>,
    /// The person's answer to "Trust this project's Claude settings?". None: never asked.
    pub claude_trust: Option<bool>,
}

impl Snapshot {
    /// Whether `device` may control the desktop's computer: what `Store::control_allows_in` answers there.
    pub(crate) fn allows(&self, device: &str) -> bool {
        let device = device.to_string();
        self.enabled && !self.revoked.contains(&device) && (!self.scoped || self.granted.contains(&device))
    }

    pub(crate) fn project(&self, id: &str) -> Option<&Project> {
        self.projects.iter().find(|project| project.id == id)
    }
}

/// The desktop app's computer as `nexus devices serve` hosts it: its link folder and its id.
#[derive(Debug, Clone)]
pub(crate) struct Desktop {
    pub dir: PathBuf,
    pub computer_id: String,
}

impl Desktop {
    /// The desktop's consent for `identity`'s account, read now. None while there is none to read.
    pub(crate) fn consent(&self, identity: &Identity) -> Option<Snapshot> {
        read(&self.dir, identity, &self.computer_id)
    }
}

/// The snapshot in `text`, when it is version 1 and for `identity`'s account and `computer_id`.
pub(crate) fn parse(text: &str, identity: &Identity, computer_id: &str) -> Option<Snapshot> {
    let snapshot = serde_json::from_str::<Snapshot>(text).ok()?;
    (snapshot.version == VERSION
        && snapshot.scope == identity.scope
        && snapshot.owner == identity.user
        && snapshot.computer_id == computer_id)
        .then_some(snapshot)
}

/// The snapshot in the link folder `dir` ([`parse`]).
pub(crate) fn read(dir: &Path, identity: &Identity, computer_id: &str) -> Option<Snapshot> {
    parse(&std::fs::read_to_string(dir.join(FILE)).ok()?, identity, computer_id)
}

/// Writes `snapshot` to the link folder `dir` when it changed: owner-only, to a new file that then replaces the old
/// one, so a reader never sees half of it.
pub(crate) fn write(dir: &Path, snapshot: &Snapshot) -> std::io::Result<()> {
    let text = serde_json::to_vec_pretty(snapshot)?;
    let path = dir.join(FILE);
    if std::fs::read(&path).is_ok_and(|old| old == text) {
        return Ok(());
    }
    let temp = dir.join(format!(".{FILE}.{}", uuid::Uuid::new_v4().simple()));
    let written = owner_only(&temp)
        .and_then(|mut file| file.write_all(&text).and_then(|()| file.sync_all()))
        .and_then(|()| std::fs::rename(&temp, &path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

fn owner_only(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// The desktop app's link host writes its consent for who it is now (`state`) to its link folder `dir`.
pub(super) fn keep(wb: &Workbench, dir: &Path, state: &State) {
    let written = wb
        .consent_snapshot(state.backend.identity(), state.backend.device_trust(), &state.info)
        .and_then(|snapshot| write(dir, &snapshot).map_err(|error| error.to_string()));
    if let Err(error) = written {
        eprintln!("nexus-workbench: device link: this computer's consent was not written: {error}");
    }
}

impl Workbench {
    /// This computer's consent for `identity`'s account under `trust`, as `info` names the computer: the switch, the
    /// phones' grants and the projects a phone may start in (`computer/worker.rs`, `phone_projects`).
    pub(crate) fn consent_snapshot(&self, identity: &Identity, trust: DeviceTrust, info: &Info) -> Result<Snapshot> {
        let store = self.store();
        let mut projects = Vec::new();
        for project in store
            .projects()?
            .into_iter()
            .filter(|project| !project.archived)
            .take(100)
        {
            let defaults = store.project_defaults(&project.id)?;
            if crate::project_defaults::phone_defaults(defaults.clone()).is_none() {
                continue;
            }
            projects.push(Project {
                claude_trust: store.claude_trust(&project.id)?,
                id: project.id,
                name: project.name,
                path: project.path,
                defaults,
            });
        }
        Ok(Snapshot {
            version: VERSION,
            scope: identity.scope.clone(),
            owner: identity.user.clone(),
            computer_id: info.computer_id.clone(),
            generation: info.generation,
            enabled: store.control_enabled_in(identity, trust)?,
            scoped: store.control_scoped(identity)?,
            granted: store.control_grants(identity)?,
            revoked: store.control_revoked(identity)?,
            projects,
        })
    }
}

#[cfg(all(test, unix))]
#[path = "consent_snapshot_tests.rs"]
mod tests;
