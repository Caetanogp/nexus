use std::path::Path;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use super::{LocalScope, Profiles, STORAGE, open_database};

pub(super) const MOVING: &str = "Local ACP is waiting for the organization rename to finish.";
const UNVERIFIED: &str = "The saved local ACP scope does not match the verified organization.";
const COLLISION: &str = "A local ACP profile already exists under the new organization handle.";

pub(super) fn schema(db: &Connection) -> Result<(), &'static str> {
    db.execute_batch(
        "create table if not exists acp_scope_organizations (
            scope text not null, installation blob not null, owner blob not null, organization text not null,
            primary key (scope,installation,owner)
         );
         create table if not exists acp_scope_moves (
            source text not null, destination text not null, installation blob not null, owner blob not null,
            organization text not null, primary key (source,installation,owner)
         );",
    )
    .map_err(|_| STORAGE)
}

pub(super) fn blocked(db: &Connection, scope: &str, owner: LocalScope) -> Result<bool, &'static str> {
    db.query_row(
        "select exists(select 1 from acp_scope_moves where (source=?1 or destination=?1) and installation=?2 and owner=?3)",
        params![scope, owner.installation.as_bytes(), owner.user.as_bytes()],
        |row| row.get(0),
    )
    .map_err(|_| STORAGE)
}

fn organization(db: &Connection, scope: &str, owner: LocalScope) -> Result<Option<String>, &'static str> {
    db.query_row(
        "select organization from acp_scope_organizations where scope=?1 and installation=?2 and owner=?3",
        params![scope, owner.installation.as_bytes(), owner.user.as_bytes()],
        |row| row.get(0),
    )
    .optional()
    .map_err(|_| STORAGE)
}

fn bind(db: &Connection, scope: &str, owner: LocalScope, org: &str, has_history: bool) -> Result<(), &'static str> {
    if let Some(existing) = organization(db, scope, owner)? {
        return (existing == org).then_some(()).ok_or(UNVERIFIED);
    }
    if has_history {
        return Err(UNVERIFIED);
    }
    // The handle alone cannot prove which organization owned a legacy approval.
    let occupied = db
        .query_row(
            "select exists(select 1 from acp_approvals where scope=?1 and installation=?2 and owner=?3)",
            params![scope, owner.installation.as_bytes(), owner.user.as_bytes()],
            |row| row.get::<_, bool>(0),
        )
        .map_err(|_| STORAGE)?;
    if occupied {
        return Err(UNVERIFIED);
    }
    db.execute(
        "insert into acp_scope_organizations(scope,installation,owner,organization) values(?1,?2,?3,?4)",
        params![scope, owner.installation.as_bytes(), owner.user.as_bytes(), org],
    )
    .map_err(|_| STORAGE)?;
    Ok(())
}

fn gateway_and_handle(scope: &str) -> Result<(&str, &str), &'static str> {
    let (gateway, handle) = scope.split_once('|').ok_or(UNVERIFIED)?;
    if gateway.is_empty() || handle.is_empty() || handle.contains('|') {
        return Err(UNVERIFIED);
    }
    Ok((gateway, handle))
}

fn verified_source(db: &Connection, from: &str, to: &str, owner: LocalScope, org: &str) -> Result<bool, &'static str> {
    let (gateway, old) = gateway_and_handle(from)?;
    let (next_gateway, new) = gateway_and_handle(to)?;
    if org.is_empty() || gateway != next_gateway || old == new {
        return Err(UNVERIFIED);
    }
    match organization(db, from, owner)? {
        Some(recorded) if recorded == org => Ok(true),
        Some(_) => Err(UNVERIFIED),
        None => Ok(false),
    }
}

impl Profiles {
    /// Bind a Desktop scope to the stable organization in an accepted account read.
    pub(crate) fn bind_desktop_scope(
        path: &Path,
        scope: &str,
        owner: LocalScope,
        org: &str,
        has_history: bool,
    ) -> Result<(), &'static str> {
        if org.is_empty() {
            return Err(UNVERIFIED);
        }
        let mut db = open_database(path)?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| STORAGE)?;
        if blocked(&tx, scope, owner)? {
            return Err(MOVING);
        }
        bind(&tx, scope, owner, org, has_history)?;
        tx.commit().map_err(|_| STORAGE)
    }

    pub(crate) fn verified_desktop_source(
        path: &Path,
        from: &str,
        to: &str,
        owner: LocalScope,
        org: &str,
    ) -> Result<bool, &'static str> {
        verified_source(&open_database(path)?, from, to, owner, org)
    }

    /// List interrupted moves for this accepted account, including those to an earlier handle.
    pub(crate) fn pending_desktop_moves(
        path: &Path,
        current: &str,
        owner: LocalScope,
        org: &str,
    ) -> Result<Vec<(String, String)>, &'static str> {
        let (gateway, _) = gateway_and_handle(current)?;
        let prefix = format!("{gateway}|");
        let db = open_database(path)?;
        let mut query = db
            .prepare(
                "select source,destination from acp_scope_moves
             where installation=?1 and owner=?2 and organization=?3
               and substr(source,1,length(?4))=?4 and substr(destination,1,length(?4))=?4
             order by source",
            )
            .map_err(|_| STORAGE)?;
        let rows = query
            .query_map(
                params![owner.installation.as_bytes(), owner.user.as_bytes(), org, prefix],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|_| STORAGE)?;
        rows.collect::<rusqlite::Result<_>>().map_err(|_| STORAGE)
    }

    /// Find earlier handles bound to this stable organization during an accepted Desktop account read.
    pub(crate) fn previous_desktop_scopes(
        path: &Path,
        to: &str,
        owner: LocalScope,
        org: &str,
    ) -> Result<Vec<String>, &'static str> {
        let (gateway, _) = gateway_and_handle(to)?;
        let prefix = format!("{gateway}|");
        let db = open_database(path)?;
        let mut statement = db
            .prepare(
                "select binding.scope from acp_scope_organizations binding
             left join acp_scope_moves pending on pending.source=binding.scope
                and pending.installation=binding.installation and pending.owner=binding.owner
             where binding.scope<>?1 and binding.installation=?2 and binding.owner=?3 and binding.organization=?4
                and substr(binding.scope,1,length(?5))=?5
             order by pending.source is null, binding.scope",
            )
            .map_err(|_| STORAGE)?;
        let rows = statement
            .query_map(
                params![to, owner.installation.as_bytes(), owner.user.as_bytes(), org, prefix],
                |row| row.get(0),
            )
            .map_err(|_| STORAGE)?;
        rows.collect::<rusqlite::Result<_>>().map_err(|_| STORAGE)
    }

    /// Keep both registry scopes closed until the corresponding history and approvals have moved.
    /// If the process exits between commits, the same verified rename can retry the history move.
    pub(crate) fn move_desktop_scope<T>(
        path: &Path,
        from: &str,
        to: &str,
        owner: LocalScope,
        org: &str,
        destination_has_history: bool,
        move_history: impl FnOnce() -> crate::Result<T>,
    ) -> crate::Result<Option<T>> {
        let mut db = open_database(path)?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| STORAGE)?;
        if !verified_source(&tx, from, to, owner, org)? {
            return Ok(None);
        }
        bind(&tx, to, owner, org, destination_has_history)?;
        let keys = params![from, to, owner.installation.as_bytes(), owner.user.as_bytes(), org];
        let other = tx
            .query_row(
                "select exists(select 1 from acp_scope_moves where installation=?3 and owner=?4
             and (source in (?1,?2) or destination in (?1,?2))
             and (source<>?1 or destination<>?2 or organization<>?5))",
                keys,
                |row| row.get::<_, bool>(0),
            )
            .map_err(|_| STORAGE)?;
        if other {
            return Err(MOVING.into());
        }
        let collision = tx
            .query_row(
                "select exists(select 1 from acp_approvals old join acp_approvals new using(installation,owner,id)
             where old.scope=?1 and new.scope=?2 and old.installation=?3 and old.owner=?4)",
                params![from, to, owner.installation.as_bytes(), owner.user.as_bytes()],
                |row| row.get::<_, bool>(0),
            )
            .map_err(|_| STORAGE)?;
        if collision {
            return Err(COLLISION.into());
        }
        tx.execute(
            "insert or ignore into acp_scope_moves(source,destination,installation,owner,organization)
             values(?1,?2,?3,?4,?5)",
            keys,
        )
        .map_err(|_| STORAGE)?;
        tx.commit().map_err(|_| STORAGE)?;

        let moved = move_history()?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| STORAGE)?;
        let marker = tx
            .execute(
                "delete from acp_scope_moves where source=?1 and destination=?2 and installation=?3 and owner=?4
             and organization=?5",
                keys,
            )
            .map_err(|_| STORAGE)?;
        if marker != 1 {
            return Err(MOVING.into());
        }
        tx.execute(
            "update acp_approvals set scope=?2 where scope=?1 and installation=?3 and owner=?4",
            params![from, to, owner.installation.as_bytes(), owner.user.as_bytes()],
        )
        .map_err(|_| STORAGE)?;
        tx.execute(
            "delete from acp_scope_organizations where scope=?1 and installation=?2 and owner=?3 and organization=?4",
            params![from, owner.installation.as_bytes(), owner.user.as_bytes(), org],
        )
        .map_err(|_| STORAGE)?;
        tx.commit().map_err(|_| STORAGE)?;
        Ok(Some(moved))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::acp_profile::{LocalProfile, Profile, ProfileId};
    use std::collections::BTreeMap;
    use uuid::Uuid;

    const OLD: &str = "offline|old";
    const NEW: &str = "offline|new";
    const ORG: &str = "stable-org";

    #[test]
    fn interrupted_scope_move_blocks_both_registries_until_verified_retry() {
        let dir = crate::acp_profile::test_registry_directory().expect("fixture directory");
        let path = dir.path().join("profiles.db");
        let owner = LocalScope {
            installation: Uuid::new_v4(),
            user: Uuid::new_v4(),
        };
        let id = ProfileId::generate();
        let open = |scope| Profiles::open(&path, scope, owner, |_, _| BTreeMap::new());
        let profile = || {
            let profile =
                Profile::parse(r#"{"version":1,"name":"Fixture","protocol":"acp","command":"/usr/bin/true"}"#)
                    .expect("parse fixture profile");
            LocalProfile::new(profile, BTreeMap::new()).expect("validate profile")
        };
        Profiles::bind_desktop_scope(&path, OLD, owner, ORG, false).expect("bind the source");
        Profiles::bind_desktop_scope(&path, NEW, owner, ORG, false).expect("bind the destination");
        let mut old = open(OLD).expect("open source");
        let mut new = open(NEW).expect("open destination");
        old.insert(id, owner, profile()).expect("save source profile");
        let review = old.review(id, owner).expect("review profile");
        old.approve(id, owner, review).expect("approve profile");
        let revision = old.resolve(id, owner).expect("approved profile").revision();
        new.insert(id, owner, profile())
            .expect("create a destination collision");
        assert!(
            Profiles::move_desktop_scope::<()>(&path, OLD, NEW, owner, ORG, false, || {
                panic!("a collision must stop before touching history")
            })
            .is_err()
        );
        assert_eq!(
            old.resolve(id, owner)
                .expect("retain approval after collision")
                .revision(),
            revision
        );
        new.remove(id, owner).expect("remove the collision");

        let interrupted = Profiles::move_desktop_scope(&path, OLD, NEW, owner, ORG, false, || -> crate::Result<()> {
            Err("the history commit was interrupted".into())
        });
        assert!(interrupted.is_err());
        assert_eq!(
            Profiles::previous_desktop_scopes(&path, NEW, owner, ORG).expect("find interrupted source"),
            [OLD]
        );
        assert!(
            Profiles::previous_desktop_scopes(&path, NEW, owner, "another-org")
                .expect("query another organization")
                .is_empty()
        );
        assert!(open(OLD).is_err());
        assert!(open(NEW).is_err());
        assert!(old.resolve(id, owner).is_none());
        assert!(old.insert(ProfileId::generate(), owner, profile()).is_err());
        assert!(
            Profiles::move_desktop_scope::<()>(&path, OLD, NEW, owner, "another-org", false, || {
                panic!("another organization must not advance the rename")
            })
            .is_err()
        );
        assert!(
            Profiles::move_desktop_scope::<()>(&path, NEW, "offline|third", owner, ORG, false, || {
                panic!("an overlapping rename must not advance while the first is incomplete")
            })
            .is_err()
        );

        assert_eq!(
            Profiles::move_desktop_scope(&path, OLD, NEW, owner, ORG, false, || Ok(())).expect("retry"),
            Some(())
        );
        assert!(
            Profiles::previous_desktop_scopes(&path, NEW, owner, ORG)
                .expect("lookup after retry")
                .is_empty()
        );
        assert!(open(OLD).expect("source reopened").resolve(id, owner).is_none());
        assert_eq!(
            open(NEW)
                .expect("destination reopened")
                .resolve(id, owner)
                .expect("approval moved")
                .revision(),
            revision
        );
    }
}
