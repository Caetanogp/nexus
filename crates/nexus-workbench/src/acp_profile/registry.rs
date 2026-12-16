use super::{Declaration, LocalProfile, LocalScope, ProfileId, policy};
use std::collections::BTreeMap;
use std::path::PathBuf;
use uuid::Uuid;

mod storage;
#[cfg(target_os = "linux")]
pub(crate) use storage::{ApprovalCheck, RunApproval};
use storage::{Storage, fingerprint};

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
}

struct Entry {
    local: LocalProfile,
    revision: Uuid,
    target: Option<PathBuf>,
    approval: Option<Declaration>,
    fingerprint: Option<[u8; 32]>,
}

impl Entry {
    fn new(local: LocalProfile) -> Self {
        Self {
            local,
            revision: Uuid::new_v4(),
            target: None,
            approval: None,
            fingerprint: None,
        }
    }

    fn invalidate(&mut self) {
        self.revision = Uuid::new_v4();
        self.approval = None;
        self.fingerprint = None;
    }

    // Track observed changes even while the first approval dialog is open.
    fn current(&mut self) -> Result<Declaration, &'static str> {
        let current = self.local.declaration()?;
        if self.target.as_ref().is_some_and(|target| *target != current.resolved)
            || self
                .fingerprint
                .is_some_and(|old| old != fingerprint(&self.local, &current))
        {
            self.invalidate();
        }
        self.target = Some(current.resolved.clone());
        policy::executable(&current.resolved)?;
        Ok(current)
    }
}

/// The declaration and its identity from the same current approval.
pub struct ApprovedProfile<'a> {
    pub(super) id: ProfileId,
    pub(super) revision: Uuid,
    pub(super) profile: &'a super::Profile,
    pub(super) declaration: &'a Declaration,
    #[cfg(target_os = "linux")]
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
        let old = self.entry_mut(id, scope)?.revision;
        let entry = self.entries.get_mut(&id).expect("checked entry");
        entry.invalidate();
        if let Some(storage) = &self.storage {
            storage.change(id, old, Some(entry))?;
        }
        Ok(())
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
        let stale = "Review this profile again for the current user and installation.";
        if review.registry != self.instance || review.id != id || review.owner != scope {
            return Err(stale);
        }
        self.check_scope(scope)?;
        let entry = self.entries.get_mut(&id).ok_or("Unknown profile.")?;
        let current = Self::check_current(self.storage.as_ref(), id, entry)?;
        if review.revision != entry.revision || review.declaration != current {
            return Err(stale);
        }
        let old = entry.revision;
        entry.invalidate();
        entry.fingerprint = Some(fingerprint(&entry.local, &review.declaration));
        if let Some(storage) = &self.storage
            && let Err(error) = storage.change(id, old, Some(entry))
        {
            entry.invalidate();
            return Err(error);
        }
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

    pub fn resolve(&mut self, id: ProfileId, scope: LocalScope) -> Option<ApprovedProfile<'_>> {
        self.check_scope(scope).ok()?;
        let entry = self.entries.get_mut(&id)?;
        entry.fingerprint?;
        let current = Self::check_current(self.storage.as_ref(), id, entry).ok()?;
        entry.fingerprint?;
        entry.approval = Some(current);
        Some(ApprovedProfile {
            id,
            revision: entry.revision,
            profile: entry.local.profile(),
            declaration: entry.approval.as_ref()?,
            #[cfg(target_os = "linux")]
            storage: self.storage.as_ref(),
        })
    }
    fn check_current(storage: Option<&Storage>, id: ProfileId, entry: &mut Entry) -> Result<Declaration, &'static str> {
        let old = entry.revision;
        if storage.is_some_and(|store| !store.current(id, entry)) {
            return Err("Reload the local ACP profile before using it.");
        }
        let current = entry.current();
        if old != entry.revision
            && let Some(store) = storage
        {
            store.change(id, old, Some(entry))?;
        }
        current
    }
}
