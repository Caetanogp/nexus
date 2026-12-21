use super::{Declaration, Entry, LocalProfile, LocalScope, ProfileId, Profiles};
use crate::acp_profile::Profile;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};
use uuid::Uuid;

const STORAGE: &str = "Could not read or save local ACP approvals.";

pub(super) struct Storage {
    db: Connection,
    scope: String,
    owner: LocalScope,
}

mod scope_move;

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn checked_database(path: &Path, flags: OpenFlags) -> Result<Connection, &'static str> {
    crate::acp_profile::registry_files::check_profile_database(path, flags.contains(OpenFlags::SQLITE_OPEN_CREATE))
        .map_err(|_| STORAGE)?;
    Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_NOFOLLOW).map_err(|_| STORAGE)
}

fn open_database(path: &Path) -> Result<Connection, &'static str> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let db = checked_database(path, OpenFlags::default().difference(OpenFlags::SQLITE_OPEN_URI))?;
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let db = Connection::open(path).map_err(|_| STORAGE)?;
    db.execute_batch(
        "create table if not exists acp_approvals (
                scope text not null,
                installation blob not null,
                owner blob not null,
                id text not null,
                profile text not null,
                revision blob not null,
                approved blob,
                primary key (scope,installation,owner,id)
            )",
    )
    .map_err(|_| STORAGE)?;
    scope_move::schema(&db)?;
    Ok(db)
}

impl Profiles {
    #[cfg(all(test, unix))]
    pub(in crate::acp_profile) fn on_busy(&mut self, callback: fn(i32) -> bool) {
        self.storage
            .as_mut()
            .expect("durable registry")
            .db
            .busy_handler(Some(callback))
            .expect("install busy handler");
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn check_persisted_scope(&self, scope: &str, owner: LocalScope) -> Result<(), &'static str> {
        self.check_scope(owner)?;
        self.storage
            .as_ref()
            .filter(|storage| storage.scope == scope)
            .map(|_| ())
            .ok_or(STORAGE)
    }

    /// Open the Desktop-owned registry for this scope. Obtain environment values from local
    /// configuration. A profile with missing values remains saved but cannot launch.
    pub fn open(
        path: &Path,
        scope: &str,
        owner: LocalScope,
        values: impl FnMut(ProfileId, &Profile) -> BTreeMap<String, String>,
    ) -> Result<Self, &'static str> {
        Self::load(|| open_database(path), scope, owner, values)
    }

    /// Read an initialized registry without creating it or changing approvals.
    pub fn open_read_only(path: &Path, scope: &str, owner: LocalScope) -> Result<Self, &'static str> {
        let open = || {
            let flags = OpenFlags::SQLITE_OPEN_READ_ONLY;
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            return checked_database(path, flags);
            #[cfg(not(any(target_os = "linux", target_os = "macos")))]
            Connection::open_with_flags(path, flags).map_err(|_| STORAGE)
        };
        Self::load(open, scope, owner, |_, _| BTreeMap::new())
    }

    fn load(
        open: impl FnOnce() -> Result<Connection, &'static str>,
        scope: &str,
        owner: LocalScope,
        mut values: impl FnMut(ProfileId, &Profile) -> BTreeMap<String, String>,
    ) -> Result<Self, &'static str> {
        if scope.trim().is_empty() {
            return Err(STORAGE);
        }
        let mut profiles = Self::new(owner)?;
        let db = open()?;
        if scope_move::blocked(&db, scope, owner)? {
            return Err(scope_move::MOVING);
        }
        {
            let mut query = db
                .prepare("select id,profile,revision,approved from acp_approvals where scope=?1 and installation=?2 and owner=?3")
                .map_err(|_| STORAGE)?;
            let mut rows = query
                .query(params![scope, owner.installation.as_bytes(), owner.user.as_bytes()])
                .map_err(|_| STORAGE)?;
            while let Some(row) = rows.next().map_err(|_| STORAGE)? {
                let id = ProfileId::parse(row.get_ref(0).map_err(|_| STORAGE)?.as_str().map_err(|_| STORAGE)?)
                    .ok_or(STORAGE)?;
                let profile = Profile::parse(row.get_ref(1).map_err(|_| STORAGE)?.as_str().map_err(|_| STORAGE)?)
                    .map_err(|_| STORAGE)?;
                let revision = Uuid::from_slice(row.get_ref(2).map_err(|_| STORAGE)?.as_blob().map_err(|_| STORAGE)?)
                    .map_err(|_| STORAGE)?;
                if revision.is_nil() {
                    return Err(STORAGE);
                }
                let fingerprint: Option<Vec<u8>> = row.get(3).map_err(|_| STORAGE)?;
                let fingerprint = fingerprint
                    .map(|bytes| bytes.try_into().map_err(|_| STORAGE))
                    .transpose()?;
                let local_values = values(id, &profile);
                // Keep the portable declaration for edit and removal even when values were lost.
                let mut entry = Entry::new(LocalProfile {
                    profile,
                    values: local_values,
                });
                entry.revision = revision;
                entry.fingerprint = fingerprint;
                profiles.entries.insert(id, entry);
            }
        }
        profiles.storage = Some(Storage {
            db,
            scope: scope.into(),
            owner,
        });
        Ok(profiles)
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl super::ApprovedProfile<'_> {
    pub(crate) fn run_approval(&self) -> crate::Result<RunApproval> {
        let storage = self.storage.ok_or(STORAGE)?;
        Ok(RunApproval {
            path: storage.db.path().filter(|path| !path.is_empty()).ok_or(STORAGE)?.into(),
            scope: storage.scope.clone(),
            owner: storage.owner,
            id: self.id(),
            revision: self.revision(),
            gate: dispatch::profile_gate(self.id()),
        })
    }

    pub(crate) fn while_approved<T>(&self, launch: impl FnOnce() -> crate::Result<T>) -> crate::Result<T> {
        let storage = self.storage.ok_or(STORAGE)?;
        // Prevent another registry from editing or revoking between the last check and spawn.
        let gate = storage.write_gate()?;
        if !current_approval(&gate, &storage.scope, storage.owner, self.id(), self.revision())? {
            return Err("The local ACP profile approval changed. Select the profile again.".into());
        }
        launch()
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod dispatch;

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Clone)]
pub(crate) struct RunApproval {
    path: std::path::PathBuf,
    scope: String,
    owner: LocalScope,
    id: ProfileId,
    revision: Uuid,
    gate: std::sync::Arc<std::sync::RwLock<()>>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn current_approval(
    gate: &Connection,
    scope: &str,
    owner: LocalScope,
    id: ProfileId,
    revision: Uuid,
) -> Result<bool, &'static str> {
    gate.query_row(
        "select exists(select 1 from acp_approvals where scope=?1 and installation=?2 and owner=?3
                 and id=?4 and revision=?5 and approved is not null)",
        params![
            scope,
            owner.installation.as_bytes(),
            owner.user.as_bytes(),
            id.to_string(),
            revision.as_bytes()
        ],
        |row| row.get::<_, bool>(0),
    )
    .map_err(|_| STORAGE)
}

impl Storage {
    fn write_gate(&self) -> Result<Transaction<'_>, &'static str> {
        let gate = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate).map_err(|_| STORAGE)?;
        if scope_move::blocked(&gate, &self.scope, self.owner)? {
            return Err(scope_move::MOVING);
        }
        Ok(gate)
    }

    pub(super) fn insert(&self, id: ProfileId, entry: &Entry) -> Result<(), &'static str> {
        let gate = self.write_gate()?;
        let inserted = gate.execute(
            "insert into acp_approvals(scope,installation,owner,id,profile,revision,approved) values (?1,?2,?3,?4,?5,?6,?7)",
            params![
                self.scope,
                self.owner.installation.as_bytes(),
                self.owner.user.as_bytes(),
                id.to_string(),
                entry.local.profile().persisted_json()?,
                entry.revision.as_bytes(),
                entry.fingerprint.as_ref().map(<[u8; 32]>::as_slice)
            ],
        )
        .map_err(|_| STORAGE)?;
        if inserted != 1 {
            return Err(STORAGE);
        }
        gate.commit().map_err(|_| STORAGE)
    }

    pub(super) fn change(&self, id: ProfileId, old: Uuid, entry: Option<&Entry>) -> Result<(), &'static str> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let gate = dispatch::profile_gate(id);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let _dispatch = gate.write().map_err(|_| STORAGE)?;
        let gate = self.write_gate()?;
        let changed = if let Some(entry) = entry {
            gate.execute(
                "update acp_approvals set profile=?6,revision=?7,approved=?8
                 where scope=?1 and installation=?2 and owner=?3 and id=?4 and revision=?5",
                params![
                    self.scope,
                    self.owner.installation.as_bytes(),
                    self.owner.user.as_bytes(),
                    id.to_string(),
                    old.as_bytes(),
                    entry.local.profile().persisted_json()?,
                    entry.revision.as_bytes(),
                    entry.fingerprint.as_ref().map(<[u8; 32]>::as_slice)
                ],
            )
        } else {
            gate.execute(
                "delete from acp_approvals where scope=?1 and installation=?2 and owner=?3 and id=?4 and revision=?5",
                params![
                    self.scope,
                    self.owner.installation.as_bytes(),
                    self.owner.user.as_bytes(),
                    id.to_string(),
                    old.as_bytes()
                ],
            )
        }
        .map_err(|_| STORAGE)?;
        if changed != 1 {
            return Err(STORAGE);
        }
        gate.commit().map_err(|_| STORAGE)
    }

    pub(super) fn current(&self, id: ProfileId, entry: &Entry) -> bool {
        if scope_move::blocked(&self.db, &self.scope, self.owner) != Ok(false) {
            return false;
        }
        self.db
            .query_row(
                "select approved from acp_approvals
             where scope=?1 and installation=?2 and owner=?3 and id=?4 and revision=?5",
                params![
                    self.scope,
                    self.owner.installation.as_bytes(),
                    self.owner.user.as_bytes(),
                    id.to_string(),
                    entry.revision.as_bytes()
                ],
                |row| row.get::<_, Option<Vec<u8>>>(0),
            )
            .optional()
            .ok()
            .flatten()
            .is_some_and(|fingerprint| fingerprint.as_deref() == entry.fingerprint.as_ref().map(<[u8; 32]>::as_slice))
    }
}

pub(super) fn fingerprint(local: &LocalProfile, declaration: &Declaration) -> [u8; 32] {
    let mut hash = Sha256::new();
    let mut add = |field: &[u8]| {
        hash.update((field.len() as u64).to_le_bytes());
        hash.update(field);
    };
    add(local.profile().portable_json().as_bytes());
    add(declaration.resolved.as_os_str().as_encoded_bytes());
    for (key, value) in &declaration.environment {
        add(key.as_bytes());
        add(value.as_bytes());
    }
    hash.finalize().into()
}

#[cfg(all(test, unix))]
#[test]
fn local_approval_survives_restart_and_stale_registries_lose_access() {
    use std::os::unix::fs::PermissionsExt;

    let dir = crate::acp_profile::test_registry_directory().expect("approval test folder");
    let db = dir.path().join("profiles.db");
    let executable = dir.path().join("fixture");
    std::fs::write(&executable, "fixture").expect("write test command");
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700))
        .expect("mark test command executable");
    let owner = LocalScope {
        installation: Uuid::new_v4(),
        user: Uuid::new_v4(),
    };
    let load = |scope, owner| {
        Profiles::open(&db, scope, owner, |_, _| {
            [("PEER_MODE".into(), "local-value".into())].into()
        })
        .expect("open the scoped approvals")
    };
    let mut profiles = load("org", owner);
    let id = ProfileId::generate();
    let profile = Profile::parse(
        &serde_json::json!({
            "version": 1, "name": "Fixture", "protocol": "acp", "command": executable, "env": ["PEER_MODE"]
        })
        .to_string(),
    )
    .expect("parse the portable request");
    profiles
        .insert(
            id,
            owner,
            LocalProfile::new(profile, [("PEER_MODE".into(), "local-value".into())].into())
                .expect("supply the profile's local value"),
        )
        .expect("save the test profile");
    let review = profiles.review(id, owner).expect("review the test profile");
    let stale = profiles
        .review(id, owner)
        .expect("capture a review from the old instance");
    profiles
        .approve(id, owner, review)
        .expect("approve the reviewed profile");
    let revision = profiles
        .resolve(id, owner)
        .expect("resolve the approved revision")
        .revision();
    drop(profiles);

    assert!(
        !std::fs::read(&db)
            .expect("read the persisted registry")
            .windows(b"local-value".len())
            .any(|bytes| bytes == b"local-value")
    );
    let mut reopened = load("org", owner);
    assert_eq!(
        reopened
            .resolve(id, owner)
            .expect("resolve the approval after restart")
            .revision(),
        revision
    );
    assert!(reopened.approve(id, owner, stale).is_err());
    assert!(load("other-org", owner).resolve(id, owner).is_none());
    let other = LocalScope {
        installation: Uuid::new_v4(),
        ..owner
    };
    assert!(load("org", other).resolve(id, other).is_none());
    let other = LocalScope {
        user: Uuid::new_v4(),
        ..owner
    };
    assert!(load("org", other).resolve(id, other).is_none());
    let mut missing_values =
        Profiles::open(&db, "org", owner, |_, _| BTreeMap::new()).expect("open without local environment values");
    assert!(missing_values.resolve(id, owner).is_none());
    assert!(reopened.resolve(id, owner).is_some());
    load("org", owner)
        .revoke(id, owner)
        .expect("revoke the original approval");
    assert!(reopened.resolve(id, owner).is_none());
    assert!(load("org", owner).resolve(id, owner).is_none());
    load("org", owner)
        .remove(id, owner)
        .expect("remove the revoked profile");
    assert!(load("org", owner).get(id, owner).is_none());
}

#[cfg(all(test, unix))]
mod write_tests;
