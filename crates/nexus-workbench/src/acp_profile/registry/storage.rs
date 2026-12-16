use super::{Declaration, Entry, LocalProfile, LocalScope, ProfileId, Profiles};
use crate::acp_profile::Profile;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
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

fn open_database(path: &Path) -> Result<Connection, &'static str> {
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
    #[cfg(target_os = "linux")]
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
        mut values: impl FnMut(ProfileId, &Profile) -> BTreeMap<String, String>,
    ) -> Result<Self, &'static str> {
        if scope.trim().is_empty() {
            return Err(STORAGE);
        }
        let mut profiles = Self::new(owner)?;
        let db = open_database(path)?;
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

#[cfg(target_os = "linux")]
pub(crate) struct RunApproval {
    path: std::path::PathBuf,
    scope: String,
    owner: LocalScope,
    id: ProfileId,
    revision: Uuid,
}

#[cfg(target_os = "linux")]
pub(crate) enum ApprovalCheck {
    Revoked,
    Unavailable,
}

#[cfg(target_os = "linux")]
pub(crate) struct RunApprovalConnection<'a> {
    key: &'a RunApproval,
    db: Connection,
}

#[cfg(target_os = "linux")]
impl RunApproval {
    pub(crate) fn matches_owner(&self, scope: &str, owner: LocalScope) -> bool {
        self.scope == scope && self.owner == owner
    }

    pub(crate) fn open(&self) -> Result<RunApprovalConnection<'_>, ApprovalCheck> {
        let db = Connection::open_with_flags(&self.path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(|_| ApprovalCheck::Unavailable)?;
        db.busy_timeout(std::time::Duration::ZERO)
            .map_err(|_| ApprovalCheck::Unavailable)?;
        Ok(RunApprovalConnection { key: self, db })
    }
}

#[cfg(target_os = "linux")]
impl RunApprovalConnection<'_> {
    pub(crate) fn while_current<T>(&self, operation: impl FnOnce() -> T) -> Result<T, ApprovalCheck> {
        let key = self.key;
        let gate = write_gate(&self.db, &key.scope, key.owner).map_err(|error| {
            if error == scope_move::MOVING {
                ApprovalCheck::Revoked
            } else {
                ApprovalCheck::Unavailable
            }
        })?;
        if !still_approved(&gate, &key.scope, key.owner, key.id, key.revision)
            .map_err(|_| ApprovalCheck::Unavailable)?
        {
            return Err(ApprovalCheck::Revoked);
        }
        Ok(operation())
    }
}

#[cfg(target_os = "linux")]
impl super::ApprovedProfile<'_> {
    pub(crate) fn run_approval(&self) -> crate::Result<RunApproval> {
        let storage = self.storage.ok_or(STORAGE)?;
        let path = std::fs::canonicalize(storage.db.path().ok_or(STORAGE)?).map_err(|_| STORAGE)?;
        Ok(RunApproval {
            path,
            scope: storage.scope.clone(),
            owner: storage.owner,
            id: self.id(),
            revision: self.revision(),
        })
    }

    pub(crate) fn while_approved<T>(&self, launch: impl FnOnce() -> crate::Result<T>) -> crate::Result<T> {
        let storage = self.storage.ok_or(STORAGE)?;
        let gate = storage.write_gate()?;
        if !still_approved(&gate, &storage.scope, storage.owner, self.id(), self.revision()).map_err(|_| STORAGE)? {
            return Err("The local ACP profile approval changed. Select the profile again.".into());
        }
        launch()
    }
}

#[cfg(target_os = "linux")]
fn still_approved(
    db: &Connection,
    scope: &str,
    owner: LocalScope,
    id: ProfileId,
    revision: Uuid,
) -> rusqlite::Result<bool> {
    db.query_row(
        "select exists(select 1 from acp_approvals where scope=?1 and installation=?2 and owner=?3
                 and id=?4 and revision=?5 and approved is not null)",
        params![
            scope,
            owner.installation.as_bytes(),
            owner.user.as_bytes(),
            id.to_string(),
            revision.as_bytes()
        ],
        |row| row.get(0),
    )
}

fn write_gate<'a>(db: &'a Connection, scope: &str, owner: LocalScope) -> Result<Transaction<'a>, &'static str> {
    let gate = Transaction::new_unchecked(db, TransactionBehavior::Immediate).map_err(|_| STORAGE)?;
    if scope_move::blocked(&gate, scope, owner)? {
        return Err(scope_move::MOVING);
    }
    Ok(gate)
}

impl Storage {
    fn write_gate(&self) -> Result<Transaction<'_>, &'static str> {
        write_gate(&self.db, &self.scope, self.owner)
    }

    pub(super) fn insert(&self, id: ProfileId, entry: &Entry) -> Result<(), &'static str> {
        let gate = self.write_gate()?;
        gate.execute(
            "insert into acp_approvals(scope,installation,owner,id,profile,revision) values (?1,?2,?3,?4,?5,?6)",
            params![
                self.scope,
                self.owner.installation.as_bytes(),
                self.owner.user.as_bytes(),
                id.to_string(),
                entry.local.profile().portable_json(),
                entry.revision.as_bytes()
            ],
        )
        .map_err(|_| STORAGE)?;
        gate.commit().map_err(|_| STORAGE)
    }

    pub(super) fn change(&self, id: ProfileId, old: Uuid, entry: Option<&Entry>) -> Result<(), &'static str> {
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
                    entry.local.profile().portable_json(),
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
    if !declaration.tools.is_empty() {
        // Earlier approvals for these requests never permitted a live tool grant.
        add(b"local ACP tool grant v1");
    }
    if declaration.tools.contains(&crate::acp_profile::ToolGroup::App) {
        // A stored request for previously unavailable app actions does not authorize scoped reads.
        add(b"local ACP scoped app actions v1");
    }
    add(declaration.resolved.as_os_str().as_encoded_bytes());
    for (key, value) in &declaration.environment {
        add(key.as_bytes());
        add(value.as_bytes());
    }
    hash.finalize().into()
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn a_pre_grant_approval_requires_review_before_tools_can_be_enabled() {
    for group in ["memory", "app"] {
        require_current_grant_approval(group);
    }
}

#[cfg(all(test, target_os = "linux"))]
fn require_current_grant_approval(group: &str) {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("approval test folder");
    let db = dir.path().join("profiles.db");
    let executable = dir.path().join("peer");
    std::fs::write(&executable, "fixture").expect("write fake executable");
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).expect("mark it executable");
    let owner = LocalScope {
        installation: Uuid::new_v4(),
        user: Uuid::new_v4(),
    };
    let id = ProfileId::generate();
    let profile = Profile::parse(
        &serde_json::json!({
            "version": 1, "protocol": "acp", "name": "Offline peer", "command": executable,
            "nexusTools": {"enabled": true, "groups": [group]},
        })
        .to_string(),
    )
    .expect("decode a portable tool request");
    let local = LocalProfile::new(profile, BTreeMap::new()).expect("no local values");
    let mut old_declaration = local.declaration().expect("resolve test peer");
    old_declaration.tools.clear();
    if group == "app" {
        // The old fingerprint included the v1 tool marker even for an unavailable app request.
        old_declaration.tools.insert(crate::acp_profile::ToolGroup::Memory);
    }
    let old_fingerprint = fingerprint(&local, &old_declaration);
    let open = || Profiles::open(&db, "offline", owner, |_, _| BTreeMap::new()).expect("open fixture approvals");
    let mut profiles = open();
    profiles.insert(id, owner, local).expect("import grants as a request");
    assert!(profiles.resolve(id, owner).is_none());
    Connection::open(&db)
        .expect("open fixture db")
        .execute(
            "update acp_approvals set approved=?1 where id=?2",
            params![old_fingerprint.as_slice(), id.to_string()],
        )
        .expect("seed the pre-grant approval");
    let mut profiles = open();
    assert!(profiles.resolve(id, owner).is_none());
    let review = profiles.review(id, owner).expect("review the current tool request");
    profiles.approve(id, owner, review).expect("approve explicitly");
    assert!(open().resolve(id, owner).is_some());
}

#[cfg(all(test, unix))]
#[test]
fn local_approval_survives_restart_and_stale_registries_lose_access() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("approval test folder");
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
