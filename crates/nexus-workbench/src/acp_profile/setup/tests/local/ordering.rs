use super::*;

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_live_guard_can_launch_an_existing_profile_before_the_proposal_write() {
    let f = Fixture::new();
    let mut other = f.open();
    let existing = f.pending();
    let first = f.stage(&existing, &other);
    let (id, ()) = existing
        .commit(f.owner, &first, &mut other, allow)
        .expect("save existing profile");
    other.on_busy(|_| false);

    let mut profiles = f.open();
    let queue = f.pending();
    let draft = f.stage(&queue, &profiles);
    let approved = other.resolve(id, f.owner.scope).expect("existing approval");
    let (saved, ()) = queue
        .commit(f.owner, &draft, &mut profiles, |_, accept| {
            accept();
            approved
                .while_approved(|| {
                    assert_eq!(f.rows(), 1);
                    Ok(())
                })
                .expect("launch gate remains available during authorization");
            Ok(())
        })
        .expect("save after authorization");
    assert_ne!(id, saved);
    assert_eq!(f.rows(), 2);
    assert!(f.open().authorized(saved, f.owner.scope).is_some());
}

#[test]
fn ending_the_run_before_acceptance_prevents_insertion() {
    let f = Fixture::new();
    let queue = f.pending();
    let mut profiles = f.open();
    let draft = f.stage(&queue, &profiles);
    let result = queue.commit(f.owner, &draft, &mut profiles, |_, accept| {
        assert_eq!(queue.set_owner(None), Some(()));
        accept();
        Ok(())
    });
    assert!(matches!(result, Err(SaveError::Stale)));
    assert_eq!(f.rows(), 0);
}

#[test]
fn acceptance_reserves_the_decision_until_the_guard_returns() {
    let f = Fixture::new();
    let queue = f.pending();
    let mut profiles = f.open();
    let draft = f.stage(&queue, &profiles);
    let (id, ()) = queue
        .commit(f.owner, &draft, &mut profiles, |_, accept| {
            accept();
            assert_eq!(f.rows(), 0);
            assert!(queue.pending(f.owner).is_none());
            assert_eq!(queue.in_flight(f.owner), Some((draft.ticket(), ())));
            assert!(queue.review(f.owner, draft.ticket()).is_err());
            assert_eq!(queue.decline_prepared(f.owner, &draft), Err(SaveError::Stale));
            assert_eq!(queue.discard_pending(f.owner, draft.ticket()), None);
            assert_eq!(queue.submit(f.owner, f.proposal(), ()), Err(SubmitError::Duplicate));
            Ok(())
        })
        .expect("accepted save");
    assert!(queue.in_flight(f.owner).is_none());
    assert!(profiles.authorized(id, f.owner.scope).is_some());
    assert_eq!(f.rows(), 1);
}

#[test]
fn an_accepted_save_completes_only_for_the_original_origin() {
    let f = Fixture::new();
    let queue = Proposals::default();
    queue.set_owner(Some(f.owner));
    let ticket = queue.submit(f.owner, f.proposal(), "original").expect("submit");
    let mut profiles = f.open();
    let preview = queue.review(f.owner, ticket).expect("preview");
    let draft = queue
        .prepare_save(f.owner, &preview, values(), &profiles)
        .expect("prepare");
    let next = owner(f.owner.scope);
    let (id, origin) = queue
        .commit(f.owner, &draft, &mut profiles, |_, accept| {
            accept();
            assert_eq!(queue.set_owner(None), None);
            queue.set_owner(Some(next));
            queue.submit(next, f.proposal(), "replacement").expect("new epoch");
            assert_eq!(f.rows(), 0);
            Err(SaveError::Stale)
        })
        .expect("finish accepted save");
    assert_eq!(origin, "original");
    assert!(f.open().authorized(id, f.owner.scope).is_some());
    assert_eq!(queue.set_owner(None), Some("replacement"));
}

fn hold_reader(reader: &Connection) {
    reader.execute_batch("begin").expect("begin read");
    let rows: u32 = reader
        .query_row("select count(*) from acp_approvals", [], |row| row.get(0))
        .expect("hold reader");
    assert_eq!(rows, 0);
}

#[test]
fn failed_commit_after_epoch_change_leaves_the_replacement_pending() {
    let f = Fixture::new();
    let queue = f.pending();
    let mut profiles = f.open();
    profiles.on_busy(|_| false);
    let draft = f.stage(&queue, &profiles);
    let next = owner(f.owner.scope);
    let reader = f.connection();
    let mut replacement = None;
    let result = queue.commit(f.owner, &draft, &mut profiles, |_, accept| {
        accept();
        assert_eq!(queue.set_owner(Some(next)), None);
        replacement = Some(queue.submit(next, f.proposal(), ()).expect("new epoch"));
        hold_reader(&reader);
        Ok(())
    });
    drop(reader);
    assert!(matches!(result, Err(SaveError::Retryable(_))));
    assert_eq!(f.rows(), 0);
    assert!(queue.in_flight(f.owner).is_none());
    assert!(matches!(
        queue.commit(f.owner, &draft, &mut profiles, allow),
        Err(SaveError::Stale)
    ));
    assert_eq!(
        queue.pending(next),
        Some((replacement.expect("replacement ticket"), ()))
    );
}

#[test]
fn failed_commit_restores_the_review_and_requires_fresh_authorization() {
    use std::sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    };

    // SQLite calls the busy handler synchronously when COMMIT needs the reader's lock.
    static QUEUE: LazyLock<Proposals> = LazyLock::new(Proposals::default);
    static LIVE: Mutex<()> = Mutex::new(());
    static UNLOCKED: AtomicBool = AtomicBool::new(false);

    let f = Fixture::new();
    let queue = &*QUEUE;
    queue.set_owner(Some(f.owner));
    queue.submit(f.owner, f.proposal(), ()).expect("submit");
    let mut profiles = f.open();
    profiles.on_busy(|_| {
        UNLOCKED.store(LIVE.try_lock().is_ok() && QUEUE.0.try_lock().is_ok(), Ordering::SeqCst);
        false
    });
    let draft = f.stage(queue, &profiles);
    let reader = f.connection();
    let result = queue.commit(f.owner, &draft, &mut profiles, |_, accept| {
        let _live = LIVE.lock().expect("live grant");
        accept();
        hold_reader(&reader);
        Ok(())
    });
    assert!(UNLOCKED.load(Ordering::SeqCst));
    assert!(matches!(result, Err(SaveError::Retryable(_))));
    drop(reader);
    assert_eq!(f.rows(), 0);
    let refused = queue.commit(f.owner, &draft, &mut profiles, |_, _| Err(SaveError::Stale));
    assert!(matches!(refused, Err(SaveError::Stale)));
    assert_eq!(f.rows(), 0);
    queue
        .commit(f.owner, &draft, &mut profiles, allow)
        .expect("authorized retry");
    assert_eq!(f.rows(), 1);
}

#[test]
fn live_and_surface_transitions_refuse_a_busy_queue() {
    let f = Fixture::new();
    let queue = f.pending();
    let profiles = f.open();
    let ticket = queue.pending(f.owner).expect("pending").0;
    let review = queue.review(f.owner, ticket).expect("open");
    {
        let _busy = queue.state();
        assert_eq!(queue.submit(f.owner, f.proposal(), ()), Err(SubmitError::Unavailable));
        assert!(matches!(
            queue.reserve_review(f.owner, ticket),
            Err(SaveError::Retryable(_))
        ));
        assert!(matches!(queue.decline(f.owner, &review), Err(SaveError::Retryable(_))));
    }
    let draft = queue
        .prepare_save(f.owner, &review, values(), &profiles)
        .expect("still current");
    let _busy = queue.state();
    assert!(matches!(
        queue.decline_prepared(f.owner, &draft),
        Err(SaveError::Retryable(_))
    ));
}

#[test]
fn delayed_resolution_cannot_rotate_a_newer_mount() {
    let f = Fixture::new();
    let queue = f.pending();
    let ticket = queue.pending(f.owner).expect("pending").0;
    let old = queue.reserve_review(f.owner, ticket).expect("first mount");
    let new = queue.reserve_review(f.owner, ticket).expect("replacement mount");
    let review = queue.resolve_review(new).expect("resolve current");
    assert!(matches!(queue.resolve_review(old), Err(SaveError::Stale)));
    queue.decline(f.owner, &review).expect("new mount remains current");
}
