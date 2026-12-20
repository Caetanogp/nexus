use super::*;
use crate::acp_profile::Profiles;
use rusqlite::Connection;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

fn executable(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, b"fixture contents, never executed").expect("write fixture");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).expect("mark executable");
    path
}

fn target(link: &Path, path: &Path) {
    if link.is_symlink() {
        fs::remove_file(link).expect("remove previous link");
    }
    symlink(path, link).expect("set target");
}

fn values() -> BTreeMap<String, String> {
    BTreeMap::from([("EXAMPLE_MODE".into(), "person-only".into())])
}

struct Fixture {
    dir: tempfile::TempDir,
    command: PathBuf,
    original: PathBuf,
    owner: OwnerEpoch,
}

impl Fixture {
    fn new() -> Self {
        let dir = crate::acp_profile::test_registry_directory().expect("fixture directory");
        let original = executable(dir.path(), "example");
        let command = dir.path().join("selected");
        target(&command, &original);
        Self {
            dir,
            command,
            original,
            owner: owner(scope()),
        }
    }

    fn proposal(&self) -> Proposal {
        validate(
            &json!({
                "version": 1, "name": "Local example", "protocol": "acp", "command": self.command,
                "args": ["--label", "two words", "", "*?[x]"],
                "env": ["EXAMPLE_MODE"],
                "nexusTools": {"enabled": false, "groups": ["terminal", "app"]}
            })
            .to_string(),
        )
        .expect("valid proposal")
    }

    fn pending(&self) -> Proposals {
        let proposals = active(self.owner);
        proposals.submit(self.owner, self.proposal(), ()).expect("submit");
        proposals
    }

    fn db(&self) -> PathBuf {
        self.dir.path().join("profiles.db")
    }

    fn open(&self) -> Profiles {
        Profiles::open(&self.db(), "workspace", self.owner.scope, |_, _| values()).expect("open registry")
    }

    fn connection(&self) -> Connection {
        Connection::open(self.db()).expect("open profile database")
    }

    fn rows(&self) -> u32 {
        self.connection()
            .query_row("select count(*) from acp_approvals", [], |row| row.get(0))
            .expect("count profile rows")
    }

    fn wrap_writes(&self) {
        self.connection()
            .execute_batch(
                "create trigger fail_save after insert on acp_approvals
                 begin select raise(abort, 'fixture write error'); end",
            )
            .expect("inject persistence failure");
    }

    fn allow_writes(&self) {
        self.connection()
            .execute_batch("drop trigger fail_save")
            .expect("remove persistence failure");
    }

    fn stage(&self, proposals: &Proposals, profiles: &Profiles) -> SaveReview {
        let review = proposals
            .review(self.owner, proposals.pending(self.owner).expect("pending").0)
            .expect("proposal review");
        proposals
            .prepare_save(self.owner, &review, values(), profiles)
            .expect("review new registry entry")
    }
}

#[test]
fn saves_the_exact_reviewed_declaration_and_reopens_it() {
    let f = Fixture::new();
    let mut profiles = f.open();
    let proposals = f.pending();
    let review = proposals
        .review(f.owner, proposals.pending(f.owner).expect("pending").0)
        .expect("review proposal");
    let preview = review.preview();
    let declaration = preview.declaration().expect("resolved");
    assert_eq!(preview.name(), "Local example");
    assert_eq!(declaration.command, f.command.to_str().expect("UTF-8 fixture"));
    assert_eq!(declaration.resolved, f.original.canonicalize().expect("canonical path"));
    assert_eq!(declaration.args, ["--label", "two words", "", "*?[x]"]);
    assert_eq!(preview.environment_names(), ["EXAMPLE_MODE"]);
    assert!(declaration.environment.is_empty());
    assert_eq!(preview.requested_groups(), [ToolGroup::Terminal, ToolGroup::App]);
    assert!(!declaration.tools_enabled && declaration.tools.is_empty());
    let draft = proposals
        .prepare_save(f.owner, &review, values(), &profiles)
        .expect("prepare");
    assert_eq!(draft.review().declaration().environment, values());
    assert_eq!(f.rows(), 0);
    let (id, ()) = proposals
        .commit(f.owner, &draft, &mut profiles, allow)
        .expect("save reviewed entry");
    assert_eq!(proposals.submit(f.owner, f.proposal(), ()), Err(SubmitError::Duplicate));
    assert!(proposals.commit(f.owner, &draft, &mut profiles, allow).is_err());
    assert_eq!(f.rows(), 1);
    drop(profiles);

    let mut reopened = f.open();
    let saved = reopened.authorized(id, f.owner.scope).expect("durable approved entry");
    assert!(saved == draft.review().declaration());
    let mut changed = Profiles::open(&f.db(), "workspace", f.owner.scope, |_, _| {
        BTreeMap::from([("EXAMPLE_MODE".into(), "different-value".into())])
    })
    .expect("open with changed local configuration");
    assert!(changed.authorized(id, f.owner.scope).is_none());
}

#[test]
fn failed_persistence_rolls_back_and_the_same_handoff_can_retry() {
    let f = Fixture::new();
    let mut profiles = f.open();
    let proposals = f.pending();
    let draft = f.stage(&proposals, &profiles);
    f.wrap_writes();
    assert!(proposals.commit(f.owner, &draft, &mut profiles, allow).is_err());
    assert_eq!(f.rows(), 0);
    assert_eq!(proposals.submit(f.owner, f.proposal(), ()), Err(SubmitError::Duplicate));
    f.allow_writes();
    let (id, ()) = proposals
        .commit(f.owner, &draft, &mut profiles, allow)
        .expect("retry the same review");
    assert!(f.open().authorized(id, f.owner.scope).is_some());
    assert_eq!(f.rows(), 1);
}

#[test]
fn discarded_failed_handoff_allows_the_same_proposal_to_be_submitted() {
    let f = Fixture::new();
    let mut profiles = f.open();
    let proposals = f.pending();
    let draft = f.stage(&proposals, &profiles);
    f.wrap_writes();
    assert!(proposals.commit(f.owner, &draft, &mut profiles, allow).is_err());
    let ticket = draft.ticket();
    drop(draft);
    proposals.discard_pending(f.owner, ticket).expect("close stale origin");
    f.allow_writes();
    proposals
        .submit(f.owner, f.proposal(), ())
        .expect("submit again in same epoch");
    let current = f.stage(&proposals, &profiles);
    assert!(proposals.commit(f.owner, &current, &mut profiles, allow).is_ok());
    assert_eq!(f.rows(), 1);
}

#[test]
fn invalid_values_or_an_interrupted_handoff_leave_a_reviewable_proposal() {
    let f = Fixture::new();
    let mut profiles = f.open();
    let proposals = f.pending();
    for invalid in [
        BTreeMap::new(),
        BTreeMap::from([("EXAMPLE_MODE".into(), "bad\0value".into())]),
    ] {
        let review = proposals
            .review(f.owner, proposals.pending(f.owner).expect("pending").0)
            .expect("proposal still pending");
        assert!(proposals.prepare_save(f.owner, &review, invalid, &profiles).is_err());
    }
    drop(f.stage(&proposals, &profiles));
    assert_eq!(f.rows(), 0);
    let current = f.stage(&proposals, &profiles);
    assert!(proposals.commit(f.owner, &current, &mut profiles, allow).is_ok());
}

#[test]
fn rejects_competing_and_stale_handoffs() {
    let f = Fixture::new();
    let mut profiles = f.open();
    let proposals = f.pending();
    let first = f.stage(&proposals, &profiles);
    let current = f.stage(&proposals, &profiles);
    assert!(proposals.commit(f.owner, &first, &mut profiles, allow).is_err());
    assert!(proposals.commit(f.owner, &current, &mut f.open(), allow).is_err());
    let returning = owner(f.owner.scope);
    proposals.set_owner(None);
    proposals.set_owner(Some(returning));
    proposals
        .submit(returning, f.proposal(), ())
        .expect("submit in new epoch");
    assert!(proposals.commit(f.owner, &current, &mut profiles, allow).is_err());
    assert!(proposals.commit(returning, &current, &mut profiles, allow).is_err());
    assert_eq!(f.rows(), 0);
    let review = proposals
        .review(returning, proposals.pending(returning).expect("pending").0)
        .expect("current review");
    let fresh = proposals
        .prepare_save(returning, &review, values(), &profiles)
        .expect("prepare");
    assert!(proposals.commit(returning, &fresh, &mut profiles, allow).is_ok());
}

#[test]
fn rejects_unresolved_or_retargeted_executables_through_final_save() {
    let f = Fixture::new();
    let mut profiles = f.open();
    let proposals = f.pending();
    fs::remove_file(&f.command).expect("remove link");
    let missing = proposals
        .review(f.owner, proposals.pending(f.owner).expect("pending").0)
        .expect("open unresolved review");
    assert!(missing.preview().declaration().is_err());
    assert!(proposals.prepare_save(f.owner, &missing, values(), &profiles).is_err());
    target(&f.command, &f.original);
    let old = proposals
        .review(f.owner, proposals.pending(f.owner).expect("pending").0)
        .expect("review original executable");
    let replacement = executable(f.dir.path(), "replacement");
    target(&f.command, &replacement);
    assert!(matches!(
        proposals.prepare_save(f.owner, &old, values(), &profiles),
        Err(SaveError::PreviewChanged)
    ));
    target(&f.command, &f.original);
    assert!(matches!(
        proposals.prepare_save(f.owner, &old, values(), &profiles),
        Err(SaveError::Stale)
    ));
    target(&f.command, &replacement);
    let draft = f.stage(&proposals, &profiles);
    target(&f.command, &f.original);
    assert!(matches!(
        proposals.commit(f.owner, &draft, &mut profiles, allow),
        Err(SaveError::PreviewChanged)
    ));
    target(&f.command, &replacement);
    assert!(matches!(
        proposals.commit(f.owner, &draft, &mut profiles, allow),
        Err(SaveError::Stale)
    ));
    assert_eq!(f.rows(), 0);
    let fresh = f.stage(&proposals, &profiles);
    assert!(proposals.commit(f.owner, &fresh, &mut profiles, allow).is_ok());
}

#[test]
fn decline_writes_nothing_and_supersedes_the_prepared_save() {
    let f = Fixture::new();
    let mut profiles = f.open();
    let proposals = f.pending();
    let draft = f.stage(&proposals, &profiles);
    let review = proposals
        .review(f.owner, proposals.pending(f.owner).expect("pending").0)
        .expect("reopen review");
    proposals.decline(f.owner, &review).expect("decline");
    assert!(proposals.discard_pending(f.owner, draft.ticket()).is_none());
    assert_eq!(proposals.submit(f.owner, f.proposal(), ()), Err(SubmitError::Declined));
    assert!(proposals.commit(f.owner, &draft, &mut profiles, allow).is_err());
    assert_eq!(f.rows(), 0);
}

#[test]
fn prepare_requires_a_durable_registry_for_the_trusted_scope() {
    let f = Fixture::new();
    let _registry = f.open();
    let proposals = f.pending();
    let wrong_owner = scope();
    let wrong = Profiles::open(&f.db(), "workspace", wrong_owner, |_, _| values()).expect("open wrong owner");
    let review = proposals
        .review(f.owner, proposals.pending(f.owner).expect("pending").0)
        .expect("proposal review");
    assert!(proposals.prepare_save(f.owner, &review, values(), &wrong).is_err());

    let ephemeral = Profiles::new(f.owner.scope).expect("in-memory registry");
    let review = proposals
        .review(f.owner, proposals.pending(f.owner).expect("pending").0)
        .expect("proposal review");
    assert!(proposals.prepare_save(f.owner, &review, values(), &ephemeral).is_err());
    assert_eq!(f.rows(), 0);
}

#[test]
fn capacity_preserves_saved_and_declined_results_until_the_owner_epoch_changes() {
    let f = Fixture::new();
    let mut profiles = f.open();
    let proposals = active(f.owner);
    let distinct = |index| {
        let mut value = request();
        value["name"] = json!(format!("Proposal {index}"));
        validate(&value.to_string()).expect("valid distinct proposal")
    };
    for index in 1..MAX_DECISIONS_PER_EPOCH {
        proposals
            .submit(f.owner, distinct(index), ())
            .expect("reserve a decision slot");
        let review = proposals
            .review(f.owner, proposals.pending(f.owner).expect("pending").0)
            .expect("review proposal");
        proposals.decline(f.owner, &review).expect("record decline");
    }

    proposals
        .submit(f.owner, f.proposal(), ())
        .expect("reserve the last decision slot");
    let saved = f.stage(&proposals, &profiles);
    f.wrap_writes();
    assert!(proposals.commit(f.owner, &saved, &mut profiles, allow).is_err());
    f.allow_writes();
    let retry = f.stage(&proposals, &profiles);
    proposals
        .commit(f.owner, &retry, &mut profiles, allow)
        .expect("save in the last slot");

    proposals.set_owner(Some(f.owner));
    assert_eq!(
        proposals.submit(f.owner, distinct(MAX_DECISIONS_PER_EPOCH), ()),
        Err(SubmitError::Capacity)
    );
    assert!(proposals.pending(f.owner).is_none());
    assert_eq!(proposals.submit(f.owner, distinct(1), ()), Err(SubmitError::Declined));
    assert_eq!(proposals.submit(f.owner, f.proposal(), ()), Err(SubmitError::Duplicate));

    let returning = owner(f.owner.scope);
    proposals.set_owner(Some(returning));
    proposals
        .submit(returning, distinct(1), ())
        .expect("new epoch can review it");
    let review = proposals
        .review(returning, proposals.pending(returning).expect("pending").0)
        .expect("review in new epoch");
    proposals.decline(returning, &review).expect("record new decision");
    proposals
        .submit(returning, distinct(MAX_DECISIONS_PER_EPOCH), ())
        .expect("new epoch has room for a distinct proposal");
    assert_eq!(f.rows(), 1);
}

fn allow(_: &(), accept: Box<dyn FnOnce() + '_>) -> Result<(), SaveError> {
    accept();
    Ok(())
}

#[test]
fn a_decline_after_preparation_wins_once() {
    let f = Fixture::new();
    let queue = f.pending();
    let mut profiles = f.open();
    let draft = f.stage(&queue, &profiles);
    let result = queue.commit(f.owner, &draft, &mut profiles, |_, accept| {
        queue.decline_prepared(f.owner, &draft).expect("decline");
        accept();
        Ok(())
    });
    assert!(matches!(result, Err(SaveError::Stale)));
    assert_eq!(queue.decline_prepared(f.owner, &draft), Err(SaveError::Stale));
    assert_eq!(queue.submit(f.owner, f.proposal(), ()), Err(SubmitError::Declined));
    assert_eq!(f.rows(), 0);
}

#[test]
fn replacing_a_prepared_ticket_keeps_the_new_origin() {
    let f = Fixture::new();
    let queue = Proposals::default();
    queue.set_owner(Some(f.owner));
    let ticket = queue.submit(f.owner, f.proposal(), "first").expect("submit");
    let mut profiles = f.open();
    let preview = queue.review(f.owner, ticket).expect("preview");
    let draft = queue
        .prepare_save(f.owner, &preview, values(), &profiles)
        .expect("prepare");
    assert_eq!(queue.decline(f.owner, &preview), Err(SaveError::Stale));
    let result = queue.commit(f.owner, &draft, &mut profiles, |origin, accept| {
        assert_eq!(*origin, "first");
        assert_eq!(queue.discard_pending(f.owner, ticket), Some("first"));
        queue.submit(f.owner, f.proposal(), "replacement").expect("replace");
        accept();
        Ok(())
    });
    assert!(matches!(result, Err(SaveError::Stale)));
    assert_eq!(f.rows(), 0);
    assert_eq!(queue.set_owner(None), Some("replacement"));
}

#[test]
fn refusal_and_queue_contention_leave_no_row_and_require_another_guard() {
    let f = Fixture::new();
    let queue = f.pending();
    let mut profiles = f.open();
    let draft = f.stage(&queue, &profiles);
    let refused = queue.commit(f.owner, &draft, &mut profiles, |_, _| Err(SaveError::Stale));
    assert!(matches!(refused, Err(SaveError::Stale)));
    assert_eq!(f.rows(), 0);
    let skipped = queue.commit(f.owner, &draft, &mut profiles, |_, _| Ok(()));
    assert!(skipped.is_err());
    assert_eq!(f.rows(), 0);
    let busy = queue.commit(f.owner, &draft, &mut profiles, |_, accept| {
        let _held = queue.state();
        accept();
        Ok(())
    });
    assert!(matches!(busy, Err(SaveError::Retryable(_))));
    assert_eq!(f.rows(), 0);
    queue.commit(f.owner, &draft, &mut profiles, allow).expect("retry");
    assert_eq!(f.rows(), 1);
    assert_eq!(queue.decline_prepared(f.owner, &draft), Err(SaveError::Stale));
}

mod ordering;
