use super::{Declaration, LocalProfile, LocalScope, Profile, ProfileId, policy};
use std::collections::BTreeMap;
use std::path::PathBuf;
use uuid::Uuid;

mod new_profile;
pub(super) use new_profile::NewReview;
mod storage;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use storage::RunApproval;
use storage::{Storage, fingerprint};

const STALE_REVIEW: &str = "Review this profile again for the current user and installation.";

/// A single decision for the displayed declaration. Approval consumes the handle.
pub struct Review {
    registry: Uuid,
    owner: LocalScope,
    id: ProfileId,
    revision: Uuid,
    declaration: Declaration,
}

impl Review {
    pub fn declaration(&self) -> &Declaration {
        &self.declaration
    }

    pub(super) fn owner(&self) -> LocalScope {
        self.owner
    }

    fn check_identity(&self, registry: Uuid, id: ProfileId, owner: LocalScope) -> Result<(), &'static str> {
        (self.registry == registry && self.id == id && self.owner == owner)
            .then_some(())
            .ok_or(STALE_REVIEW)
    }

    fn checked_fingerprint(&self, entry: &Entry, current: &Declaration) -> Result<[u8; 32], &'static str> {
        if self.revision != entry.revision || self.declaration != *current {
            return Err(STALE_REVIEW);
        }
        Ok(fingerprint(&entry.local, current))
    }
}

struct Entry {
    local: LocalProfile,
    revision: Uuid,
    target: Option<PathBuf>,
    approval: Option<Declaration>,
    fingerprint: Option<[u8; 32]>,
    pending_invalidation: bool,
}

impl Entry {
    fn new(local: LocalProfile) -> Self {
        Self {
            local,
            revision: Uuid::new_v4(),
            target: None,
            approval: None,
            fingerprint: None,
            pending_invalidation: false,
        }
    }

    fn declaration_changed(&self, current: &Declaration) -> bool {
        self.target.as_ref().is_some_and(|target| *target != current.resolved)
            || self
                .fingerprint
                .is_some_and(|old| old != fingerprint(&self.local, current))
    }
}

/// The declaration and its identity from the same current approval.
pub struct ApprovedProfile<'a> {
    pub(super) id: ProfileId,
    pub(super) revision: Uuid,
    pub(super) profile: &'a super::Profile,
    pub(super) declaration: &'a Declaration,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    storage: Option<&'a Storage>,
}

impl<'a> ApprovedProfile<'a> {
    pub fn id(&self) -> ProfileId {
        self.id
    }

    pub fn revision(&self) -> Uuid {
        self.revision
    }

    pub fn name(&self) -> &'a str {
        self.profile.name()
    }

    pub fn declaration(&self) -> &'a Declaration {
        self.declaration
    }
}

/// Keep one registry per local user and installation. Edits replace the old entry.
pub struct Profiles {
    instance: Uuid,
    owner: LocalScope,
    entries: BTreeMap<ProfileId, Entry>,
    storage: Option<Storage>,
}

impl Profiles {
    pub fn new(owner: LocalScope) -> Result<Self, &'static str> {
        if owner.user.is_nil() || owner.installation.is_nil() {
            return Err("Supply a local user and installation.");
        }
        Ok(Self {
            instance: Uuid::new_v4(),
            owner,
            entries: BTreeMap::new(),
            storage: None,
        })
    }

    fn check_scope(&self, scope: LocalScope) -> Result<(), &'static str> {
        (self.owner == scope)
            .then_some(())
            .ok_or("Profile registry belongs to another user or installation.")
    }

    pub fn insert(&mut self, id: ProfileId, scope: LocalScope, profile: LocalProfile) -> Result<(), &'static str> {
        self.check_scope(scope)?;
        match self.entries.entry(id) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                let entry = Entry::new(profile);
                if let Some(storage) = &self.storage {
                    storage.insert(id, &entry)?;
                }
                slot.insert(entry);
                Ok(())
            }
            std::collections::btree_map::Entry::Occupied(_) => Err("Duplicate local profile id."),
        }
    }

    /// Profiles with an approval on record. Launch still rechecks the declaration.
    pub fn approved_profiles(&self, scope: LocalScope) -> impl Iterator<Item = (ProfileId, &Profile)> {
        self.entries.iter().filter_map(move |(&id, entry)| {
            (self.owner == scope && entry.fingerprint.is_some()).then_some((id, entry.local.profile()))
        })
    }

    pub fn get(&self, id: ProfileId, scope: LocalScope) -> Option<&LocalProfile> {
        self.check_scope(scope).ok()?;
        self.entries.get(&id).map(|entry| &entry.local)
    }

    pub fn remove(&mut self, id: ProfileId, scope: LocalScope) -> Result<(), &'static str> {
        self.check_scope(scope)?;
        let entry = self.entries.get(&id).ok_or("Unknown profile.")?;
        if let Some(storage) = &self.storage {
            storage.change(id, entry.revision, None)?;
        }
        self.entries.remove(&id);
        Ok(())
    }

    pub fn edit(&mut self, id: ProfileId, scope: LocalScope, replacement: LocalProfile) -> Result<(), &'static str> {
        let old = self.entry_mut(id, scope)?.revision;
        let entry = Entry::new(replacement);
        if let Some(storage) = &self.storage {
            storage.change(id, old, Some(&entry))?;
        }
        self.entries.insert(id, entry);
        Ok(())
    }

    fn entry_mut(&mut self, id: ProfileId, scope: LocalScope) -> Result<&mut Entry, &'static str> {
        self.check_scope(scope)?;
        self.entries.get_mut(&id).ok_or("Unknown profile.")
    }

    pub fn revoke(&mut self, id: ProfileId, scope: LocalScope) -> Result<(), &'static str> {
        self.check_scope(scope)?;
        let entry = self.entries.get_mut(&id).ok_or("Unknown profile.")?;
        Self::save_approval(self.storage.as_ref(), id, entry, None)
    }

    /// Resolve off the UI thread. No command runs during review or approval.
    pub fn review(&mut self, id: ProfileId, scope: LocalScope) -> Result<Review, &'static str> {
        let registry = self.instance;
        self.check_scope(scope)?;
        let entry = self.entries.get_mut(&id).ok_or("Unknown profile.")?;
        let declaration = Self::check_current(self.storage.as_ref(), id, entry)?;
        Ok(Review {
            registry,
            owner: scope,
            id,
            revision: entry.revision,
            declaration,
        })
    }

    pub fn approve(&mut self, id: ProfileId, scope: LocalScope, review: Review) -> Result<(), &'static str> {
        review.check_identity(self.instance, id, scope)?;
        self.check_scope(scope)?;
        let entry = self.entries.get_mut(&id).ok_or("Unknown profile.")?;
        let current = Self::check_current(self.storage.as_ref(), id, entry)?;
        let value = review.checked_fingerprint(entry, &current)?;
        Self::save_approval(self.storage.as_ref(), id, entry, Some(value))?;
        entry.approval = Some(review.declaration);
        Ok(())
    }

    /// Recheck immediately before launch. Use the resolved path and a cleared environment.
    /// Build a fresh platform baseline for home, search path, locale and temporary files as needed.
    /// Add approved values explicitly. Never inherit the parent environment.
    /// Approval compares declarations. It cannot detect new bytes at the same path.
    pub fn authorized(&mut self, id: ProfileId, scope: LocalScope) -> Option<&Declaration> {
        self.resolve(id, scope).map(|profile| profile.declaration())
    }

    /// Check the saved approval without changing its revision or revoking it.
    pub fn check_approval(&self, id: ProfileId, scope: LocalScope) -> Result<(), &'static str> {
        self.check_scope(scope)?;
        let entry = self.entries.get(&id).ok_or(STALE_REVIEW)?;
        if entry.fingerprint.is_none()
            || entry.pending_invalidation
            || self.storage.as_ref().is_some_and(|store| !store.current(id, entry))
        {
            return Err(STALE_REVIEW);
        }
        let current = entry.local.declaration()?;
        if entry.declaration_changed(&current) {
            return Err(STALE_REVIEW);
        }
        policy::executable(&current.resolved)
    }

    pub fn resolve(&mut self, id: ProfileId, scope: LocalScope) -> Option<ApprovedProfile<'_>> {
        self.check_scope(scope).ok()?;
        let entry = self.entries.get_mut(&id)?;
        if entry.fingerprint.is_none() && !entry.pending_invalidation {
            return None;
        }
        let current = Self::check_current(self.storage.as_ref(), id, entry).ok()?;
        entry.fingerprint?;
        entry.approval = Some(current);
        Some(ApprovedProfile {
            id,
            revision: entry.revision,
            profile: entry.local.profile(),
            declaration: entry.approval.as_ref()?,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            storage: self.storage.as_ref(),
        })
    }
    fn save_approval(
        storage: Option<&Storage>,
        id: ProfileId,
        entry: &mut Entry,
        fingerprint: Option<[u8; 32]>,
    ) -> Result<(), &'static str> {
        let old_revision = entry.revision;
        let old_fingerprint = entry.fingerprint;
        entry.revision = Uuid::new_v4();
        entry.fingerprint = fingerprint;
        entry.approval = None;
        if let Some(store) = storage
            && let Err(error) = store.change(id, old_revision, Some(entry))
        {
            // Keep the persisted comparison key for the retry, while refusing launch and old reviews.
            entry.revision = old_revision;
            entry.fingerprint = old_fingerprint;
            entry.pending_invalidation = true;
            return Err(error);
        }
        entry.pending_invalidation = false;
        Ok(())
    }

    fn check_current(storage: Option<&Storage>, id: ProfileId, entry: &mut Entry) -> Result<Declaration, &'static str> {
        if storage.is_some_and(|store| !store.current(id, entry)) {
            return Err("Reload the local ACP profile before using it.");
        }
        if entry.pending_invalidation {
            Self::save_approval(storage, id, entry, None)?;
        }
        let current = entry.local.declaration()?;
        let changed = entry.declaration_changed(&current);
        entry.target = Some(current.resolved.clone());
        if changed {
            Self::save_approval(storage, id, entry, None)?;
        }
        policy::executable(&current.resolved)?;
        Ok(current)
    }
}
