use super::{Entry, LocalProfile, LocalScope, ProfileId, Profiles, Review};
use crate::acp_profile::setup::SaveError;

/// A registry review for an entry that has never been inserted.
pub(in crate::acp_profile) struct NewReview {
    entry: Entry,
    review: Review,
}

impl NewReview {
    pub(in crate::acp_profile) fn review(&self) -> &Review {
        &self.review
    }
}

pub(in crate::acp_profile) struct Prepared<'a> {
    storage: &'a super::Storage,
    entries: &'a mut std::collections::BTreeMap<ProfileId, Entry>,
    id: ProfileId,
    approved: Entry,
}

impl Prepared<'_> {
    pub(in crate::acp_profile) fn commit<O: Clone>(
        self,
        reservation: crate::acp_profile::setup::Reservation<'_, O>,
    ) -> Result<ProfileId, &'static str> {
        let id = self.persist()?;
        reservation.saved();
        Ok(id)
    }

    fn persist(self) -> Result<ProfileId, &'static str> {
        self.storage.insert(self.id, &self.approved)?;
        self.entries.insert(self.id, self.approved);
        Ok(self.id)
    }
}

impl Profiles {
    pub(in crate::acp_profile) fn review_new(
        &self,
        scope: LocalScope,
        local: LocalProfile,
    ) -> Result<NewReview, SaveError> {
        self.check_scope(scope).map_err(SaveError::Retryable)?;
        self.durable_storage().map_err(SaveError::Retryable)?;
        let mut entry = Entry::new(local);
        let id = ProfileId::generate();
        let declaration = Self::check_current(None, id, &mut entry).map_err(|_| SaveError::PreviewChanged)?;
        let review = Review {
            registry: self.instance,
            owner: scope,
            id,
            revision: entry.revision,
            declaration,
        };
        Ok(NewReview { entry, review })
    }

    pub(in crate::acp_profile) fn prepare_reviewed(
        &mut self,
        scope: LocalScope,
        draft: &NewReview,
    ) -> Result<Prepared<'_>, SaveError> {
        let NewReview { entry, review } = draft;
        let id = review.id;
        review
            .check_identity(self.instance, id, scope)
            .map_err(SaveError::Retryable)?;
        self.check_scope(scope).map_err(SaveError::Retryable)?;
        let storage = self.storage.as_ref().ok_or(SaveError::Retryable(
            "Open the durable local ACP profile registry first.",
        ))?;
        if self.entries.contains_key(&id) {
            return Err(SaveError::Retryable("Duplicate local profile id."));
        }

        let mut approved = Entry::new(LocalProfile {
            profile: entry.local.profile.clone(),
            values: entry.local.values.clone(),
        });
        approved.revision = entry.revision;
        let current = Self::check_current(None, id, &mut approved).map_err(|_| SaveError::PreviewChanged)?;
        approved.fingerprint = Some(
            review
                .checked_fingerprint(&approved, &current)
                .map_err(|_| SaveError::PreviewChanged)?,
        );
        approved.approval = Some(current);
        Ok(Prepared {
            storage,
            entries: &mut self.entries,
            id,
            approved,
        })
    }

    fn durable_storage(&self) -> Result<&super::Storage, &'static str> {
        self.storage
            .as_ref()
            .ok_or("Open the durable local ACP profile registry first.")
    }
}

#[cfg(all(test, unix))]
#[test]
fn a_new_review_cannot_overwrite_a_row_created_by_another_registry() {
    use super::super::Profile;
    use std::{collections::BTreeMap, fs, os::unix::fs::PermissionsExt};
    use uuid::Uuid;

    let dir = crate::acp_profile::test_registry_directory().expect("fixture directory");
    let database = dir.path().join("profiles.db");
    let command = dir.path().join("example");
    fs::write(&command, "fixture contents, never executed").expect("write fixture");
    fs::set_permissions(&command, fs::Permissions::from_mode(0o700)).expect("mark executable");
    let scope = LocalScope {
        installation: Uuid::new_v4(),
        user: Uuid::new_v4(),
    };
    let local = |name| {
        let json = serde_json::json!({
            "version": 1, "name": name, "protocol": "acp", "command": command
        });
        LocalProfile::new(
            Profile::parse(&json.to_string()).expect("parse fixture"),
            BTreeMap::new(),
        )
        .expect("build local profile")
    };
    let open = || Profiles::open(&database, "workspace", scope, |_, _| BTreeMap::new()).expect("open registry");
    let mut profiles = open();
    let new = profiles
        .review_new(scope, local("Proposal"))
        .expect("review unsaved entry");
    let id = new.review.id;
    let mut concurrent = open();
    concurrent.insert(id, scope, local("Existing")).expect("occupy id");
    let review = concurrent.review(id, scope).expect("review existing profile");
    concurrent.approve(id, scope, review).expect("approve existing profile");

    let prepared = profiles.prepare_reviewed(scope, &new).expect("prepare in memory");
    assert!(prepared.persist().is_err());
    assert!(profiles.get(id, scope).is_none());
    assert_eq!(open().resolve(id, scope).expect("existing approval").name(), "Existing");
}
