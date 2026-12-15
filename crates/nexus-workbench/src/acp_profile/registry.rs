use super::{Declaration, LocalProfile, LocalScope, ProfileId, policy};
use std::collections::BTreeMap;
use std::path::PathBuf;
use uuid::Uuid;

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
}

impl Entry {
    fn new(local: LocalProfile) -> Self {
        Self {
            local,
            revision: Uuid::new_v4(),
            target: None,
            approval: None,
        }
    }

    fn invalidate(&mut self) {
        self.revision = Uuid::new_v4();
        self.approval = None;
    }

    // Track observed changes even while the first approval dialog is open.
    fn current(&mut self) -> Result<Declaration, &'static str> {
        let current = self.local.declaration()?;
        if self.target.as_ref().is_some_and(|target| *target != current.resolved)
            || self.approval.as_ref().is_some_and(|old| *old != current)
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
                slot.insert(Entry::new(profile));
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
        self.entries.remove(&id).ok_or("Unknown profile.")?;
        Ok(())
    }

    pub fn edit(&mut self, id: ProfileId, scope: LocalScope, replacement: LocalProfile) -> Result<(), &'static str> {
        let entry = self.entry_mut(id, scope)?;
        *entry = Entry::new(replacement);
        Ok(())
    }

    fn entry_mut(&mut self, id: ProfileId, scope: LocalScope) -> Result<&mut Entry, &'static str> {
        self.check_scope(scope)?;
        self.entries.get_mut(&id).ok_or("Unknown profile.")
    }

    pub fn revoke(&mut self, id: ProfileId, scope: LocalScope) -> Result<(), &'static str> {
        self.entry_mut(id, scope)?.invalidate();
        Ok(())
    }

    /// Resolve off the UI thread. No command runs during review or approval.
    pub fn review(&mut self, id: ProfileId, scope: LocalScope) -> Result<Review, &'static str> {
        let registry = self.instance;
        let entry = self.entry_mut(id, scope)?;
        let declaration = entry.current()?;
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
        let entry = self.entry_mut(id, scope)?;
        if review.revision != entry.revision || review.declaration != entry.current()? {
            return Err(stale);
        }
        entry.invalidate();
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
        let entry = self.entry_mut(id, scope).ok()?;
        entry.approval.as_ref()?;
        entry.current().ok()?;
        Some(ApprovedProfile {
            id,
            revision: entry.revision,
            profile: entry.local.profile(),
            declaration: entry.approval.as_ref()?,
        })
    }
}
