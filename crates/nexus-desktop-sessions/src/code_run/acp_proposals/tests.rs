use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use nexus_workbench::acp_profile::setup::validate;

use super::{queue::fixture_run, *};

fn proposal(name: &str) -> Proposal {
    #[cfg(not(windows))]
    let command = "/opt/example/acp";
    #[cfg(windows)]
    let command = r"C:\Example\acp.exe";
    validate(&serde_json::json!({"version":1,"name":name,"protocol":"acp","command":command}).to_string())
        .expect("portable proposal")
}

struct Fixture {
    adapter: Arc<Adapter>,
    read: Arc<AtomicU64>,
    installation: Uuid,
    composer_account: AccountGateway,
    receiver: mpsc::Receiver<()>,
}

impl Fixture {
    fn new() -> Self {
        let adapter = Arc::new(Adapter::new(PathBuf::new(), mcp_setup::Slot::default()));
        let (_, receiver) = adapter.mount().unwrap();
        let fixture = Self {
            adapter,
            read: Arc::new(AtomicU64::new(1)),
            installation: Uuid::new_v4(),
            composer_account: AccountGateway::fixture(Arc::new(nexus_desktop_gateway::Gateway::for_view_test_at(
                super::super::runtime(),
                "https://gateway.invalid",
            ))),
            receiver,
        };
        fixture.account("a");
        fixture
    }

    fn account(&self, name: &str) {
        self.adapter.set_account(Some(AccountBinding {
            scope: format!("https://gateway.invalid|{name}"),
            user: local_acp::person_id(name),
            organization: name.into(),
            composer_account: self.composer_account.clone(),
            execution: ExecutionAuthority::from_read(self.read.clone(), self.read.load(Ordering::SeqCst)),
            installation: Some(self.installation),
        }));
    }

    fn authority(&self) -> Authority {
        self.adapter.authority().expect("ready authority")
    }

    fn submit(&self, run: Arc<Run>, proposal: Proposal) -> Outcome {
        let authority = self.authority();
        let outcome =
            self.adapter
                .control
                .lock()
                .unwrap()
                .receipts
                .submit(&self.adapter.proposals, &authority, run, proposal);
        let signal = self
            .adapter
            .control
            .lock()
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .signal
            .clone();
        notify_pending(outcome, &signal)
    }

    fn surface(&self) -> Uuid {
        self.adapter.control.lock().unwrap().surface.as_ref().unwrap().id
    }

    fn review(&self) -> ProposalReview {
        let authority = self.authority();
        let (ticket, _) = self.adapter.live_pending(&authority).unwrap();
        self.adapter.resolve_review(&authority, self.surface(), ticket).unwrap()
    }

    fn decline(&self, surface: Uuid, review: &ProposalReview) -> Result<(), &'static str> {
        let authority = self.authority();
        self.adapter.decline(&authority, surface, review.ticket(), || {
            self.adapter.proposals.decline(owner_epoch(&authority), review)
        })
    }

    fn receipt_count(&self) -> usize {
        self.adapter.control.lock().unwrap().receipts.len()
    }

    fn status(&self, run: &Run) -> Outcome {
        self.adapter.status_for(&self.authority(), &run.origin)
    }
}

#[test]
fn remount_preserves_draft_decisions_and_private_receipts_but_invalidates_clicks() {
    let mut f = Fixture::new();
    let original = f.authority();
    let first = fixture_run("first", "run", |_| true);
    let next = fixture_run("first", "next", |_| true);
    let other = fixture_run("other", "run", |_| true);
    assert!(matches!(f.submit(first.clone(), proposal("First")), Outcome::Pending));
    f.decline(f.surface(), &f.review()).unwrap();
    assert!(matches!(f.submit(next.clone(), proposal("Next")), Outcome::Pending));
    let old = f.surface();
    let review = f.review();
    f.adapter.unmount(old);
    assert!(f.adapter.authority().is_none());
    let (fresh, rx) = f.adapter.mount().unwrap();
    f.receiver = rx;
    f.receiver.try_recv().expect("remount wakes the new surface");
    f.adapter.unmount(old);
    assert!(f.authority().same_epoch(&original));
    assert!(f.decline(old, &review).is_err());
    assert!(matches!(f.status(&first), Outcome::Declined));
    assert!(matches!(f.status(&next), Outcome::Pending));
    assert!(matches!(f.status(&other), Outcome::Unavailable));
    let replacement = f.review();
    assert_eq!(replacement.ticket(), review.ticket());
    assert!(f.adapter.resolve_review(&original, old, review.ticket()).is_err());
    assert!(f.decline(fresh, &review).is_err());
    f.decline(fresh, &replacement).unwrap();
    assert!(matches!(f.submit(other.clone(), proposal("First")), Outcome::Conflict));
    assert!(matches!(f.status(&other), Outcome::Unavailable));
    f.account("b");
    f.account("a");
    assert!(!original.same_epoch(&f.authority()));
    assert!(matches!(f.status(&first), Outcome::Unavailable));
    assert!(matches!(f.submit(other, proposal("First")), Outcome::Pending));
}

#[test]
fn an_ended_run_cannot_discard_a_replacement() {
    let f = Fixture::new();
    let ended = Arc::new(AtomicBool::new(false));
    let run = {
        let ended = ended.clone();
        let adapter = Arc::downgrade(&f.adapter);
        fixture_run("session", "old", move |_| {
            let adapter = adapter.upgrade().unwrap();
            assert!(adapter.control.try_lock().is_ok());
            !ended.load(Ordering::SeqCst)
        })
    };
    f.submit(run, proposal("Draft"));
    let review = f.review();
    ended.store(true, Ordering::SeqCst);
    assert!(f.decline(f.surface(), &review).is_err());
    let next = fixture_run("session", "new", |_| true);
    assert!(matches!(f.submit(next.clone(), proposal("Draft")), Outcome::Pending));
    assert!(
        f.adapter
            .proposals
            .discard_pending(owner_epoch(&f.authority()), review.ticket())
            .is_none()
    );
    assert!(matches!(f.status(&next), Outcome::Pending));
}

#[test]
fn current_auth_and_a_live_review_receiver_are_required() {
    let mut f = Fixture::new();
    let authority = f.authority();
    f.account("a");
    assert!(f.authority().same_epoch(&authority));
    f.read.fetch_add(1, Ordering::SeqCst);
    assert!(f.adapter.authority().is_none());
    f.account("a");
    assert!(!f.authority().same_epoch(&authority));
    f.receiver.close();
    assert!(f.adapter.authority().is_none());
}

#[test]
fn every_origin_keeps_its_receipt_through_the_last_decision() {
    let mut f = Fixture::new();
    let run = |number: usize| fixture_run("lead", &number.to_string(), |_| true);
    for number in 0..64 {
        assert!(matches!(
            f.submit(run(number), proposal(&format!("Draft {number}"))),
            Outcome::Pending
        ));
        f.receiver.try_recv().unwrap();
        f.decline(f.surface(), &f.review()).unwrap();
    }
    for number in 0..64 {
        assert!(matches!(f.status(&run(number)), Outcome::Declined));
    }
    assert!(matches!(f.submit(run(64), proposal("Draft 0")), Outcome::Conflict));
    assert!(matches!(f.submit(run(64), proposal("Later")), Outcome::Unavailable));
    assert!(f.receiver.try_recv().is_err());
    assert!(matches!(f.status(&run(64)), Outcome::Unavailable));
    assert!(matches!(f.status(&run(0)), Outcome::Declined));
    assert_eq!(f.receipt_count(), 64);
    f.account("b");
    assert_eq!(f.receipt_count(), 0);
    f.account("a");
    assert!(matches!(f.status(&run(0)), Outcome::Unavailable));
}

#[test]
fn discarded_runs_leave_only_the_decided_receipt() {
    let f = Fixture::new();
    let first = fixture_run("lead", "first", |_| true);
    f.submit(first.clone(), proposal("First"));
    f.decline(f.surface(), &f.review()).unwrap();
    for number in 0..128 {
        let ended = fixture_run("lead", &number.to_string(), |_| false);
        assert!(matches!(
            f.submit(ended.clone(), proposal("Discarded")),
            Outcome::Pending
        ));
        assert_eq!(f.receipt_count(), 2);
        assert!(f.adapter.live_pending(&f.authority()).is_err());
        assert_eq!(f.receipt_count(), 1);
        assert!(matches!(f.status(&ended), Outcome::Unavailable));
        assert!(matches!(f.status(&first), Outcome::Declined));
    }
}

#[test]
fn status_stays_pending_between_queue_completion_and_recording() {
    let f = Fixture::new();
    let run = fixture_run("lead", "same", |_| true);
    assert!(matches!(f.submit(run.clone(), proposal("First")), Outcome::Pending));
    let owner = owner_epoch(&f.authority());
    let completed = f.adapter.proposals.decline(owner, &f.review()).unwrap();
    assert!(f.adapter.proposals.in_flight(owner).is_none());
    assert!(matches!(f.status(&run), Outcome::Pending));

    completed.record(Outcome::Declined);
    assert!(matches!(f.status(&run), Outcome::Declined));
    let retry = fixture_run("lead", "same", |_| true);
    assert!(matches!(f.submit(retry, proposal("First")), Outcome::Conflict));
    assert!(matches!(f.status(&run), Outcome::Declined));
}

#[test]
fn a_late_discard_or_completion_cannot_replace_the_same_origins_new_receipt() {
    let f = Fixture::new();
    let old = fixture_run("lead", "same", |_| false);
    f.submit(old.clone(), proposal("First"));
    assert!(f.adapter.live_pending(&f.authority()).is_err());
    let current = fixture_run("lead", "same", |_| true);
    f.submit(current.clone(), proposal("Second"));
    old.record(Outcome::Applied);
    f.adapter.control.lock().unwrap().receipts.discard(&old);
    f.decline(f.surface(), &f.review()).unwrap();
    assert_eq!(f.receipt_count(), 1);
    assert!(matches!(f.status(&current), Outcome::Declined));
    let next = fixture_run("lead", "same", |_| true);
    assert!(matches!(f.submit(next.clone(), proposal("Third")), Outcome::Pending));
    assert_eq!(f.receipt_count(), 1);
    assert!(matches!(f.status(&next), Outcome::Pending));
}

#[test]
fn composer_provenance_matches_the_sign_in_and_does_not_gate_an_existing_review() {
    const CHILD: &str = "ACP_PROPOSAL_COMPOSER_FIXTURE";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().expect("test executable"))
            .args(["--exact", "code_run::acp_proposals::tests::composer_provenance_matches_the_sign_in_and_does_not_gate_an_existing_review"])
            .env(CHILD, "1")
            .output()
            .expect("run fixture in isolation from other settings tests");
        assert!(
            output.status.success(),
            "{}
{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        return;
    }
    let mut fixture = Fixture::new();
    let (gateway, _) = nexus_desktop_gateway::Gateway::for_authenticated_view_test_at(
        super::super::runtime(),
        "https://gateway.invalid",
        "test-auth-a",
    );
    let (first, _) = gateway.window();
    let (second, _) = gateway.window();
    let canonical: Arc<dyn crate::backend::Backend> = Arc::new(gateway);
    // Desktop uses the app backend for both handles, even for reads from different window sides.
    let account_for = |side: &nexus_desktop_gateway::Gateway| {
        AccountGateway::for_credential(canonical.clone(), side.account_credential().unwrap()).unwrap()
    };
    fixture.composer_account = account_for(&first);
    fixture.account("a");
    let authority = fixture.authority();
    let slot = &fixture.adapter.composer;
    assert!(authority.composer_authority.is_none());
    let foreign = AccountGateway::fixture(Arc::new(second.clone()));
    assert!(foreign.current() && fixture.composer_account.current());
    assert_eq!(foreign.url(), fixture.composer_account.url());
    slot.set(&authority.scope, Some((foreign, "Personal".into())));
    assert!(fixture.authority().composer_authority.is_none());
    slot.set(
        "https://gateway.invalid|other",
        Some((fixture.composer_account.clone(), "Personal".into())),
    );
    assert!(fixture.authority().composer_authority.is_none());
    slot.set(&authority.scope, Some((account_for(&second), "Personal".into())));
    assert!(!crate::desktop_settings::writable());
    let admitted = fixture.authority();
    assert!(admitted.composer_authority.is_some());
    assert_eq!(admitted.composer_authority, slot.authority());

    let run = fixture_run("lead", "run", |_| true);
    let composer = admitted.composer_authority.as_deref().unwrap();
    let (outcome, signal) = fixture
        .adapter
        .enqueue(&admitted, composer, run.clone(), proposal("Draft"))
        .unwrap();
    assert!(matches!(notify_pending(outcome, &signal), Outcome::Pending));
    fixture
        .receiver
        .try_recv()
        .expect("the holder receives its pending proposal");
    let review = fixture.review();
    slot.clear();
    let after = fixture.authority();
    assert!(after.composer_authority.is_none());
    assert!(after.same_epoch(&admitted));
    fixture.decline(fixture.surface(), &review).unwrap();
    assert!(matches!(fixture.status(&run), Outcome::Declined));
}

#[cfg(unix)]
#[path = "save_tests.rs"]
mod saves;

#[test]
fn busy_control_refuses_acceptance_before_running_the_decision() {
    let f = Fixture::new();
    let authority = f.authority();
    let surface = f.surface();
    let run = fixture_run("session", "run", |_| true);
    let _held = f.adapter.control.lock().unwrap();
    let result: Result<(), SaveError> = f
        .adapter
        .accept(&authority, surface, &run, || panic!("busy control accepted a decision"));
    assert!(matches!(result, Err(SaveError::Retryable(_))));
}

#[test]
fn an_unloadable_decline_only_removes_its_ticket_and_records_the_decision() {
    let f = Fixture::new();
    let surface = f.surface();
    assert!(
        f.adapter.surface_authority(surface).is_err(),
        "the fixture has no registered installation"
    );
    let first = fixture_run("first", "run", |_| true);
    assert!(matches!(f.submit(first, proposal("First")), Outcome::Pending));
    let (_, stale) = f.adapter.pending_decline(surface).unwrap().unwrap();
    f.decline(surface, &f.review()).unwrap();

    let second = fixture_run("second", "run", |_| true);
    assert!(matches!(f.submit(second.clone(), proposal("Second")), Outcome::Pending));
    assert_eq!(f.adapter.decline_pending(surface, stale), Err(STALE));
    assert!(matches!(f.status(&second), Outcome::Pending));

    let (_, current) = f.adapter.pending_decline(surface).unwrap().unwrap();
    f.adapter.decline_pending(surface, current).unwrap();
    assert!(f.adapter.pending_decline(surface).unwrap().is_none());
    assert!(matches!(f.status(&second), Outcome::Declined));
    assert!(matches!(f.submit(second, proposal("Second")), Outcome::Conflict));
}

#[test]
fn an_unloadable_decline_cannot_cross_an_account_epoch() {
    let f = Fixture::new();
    let surface = f.surface();
    let first = fixture_run("first", "run", |_| true);
    assert!(matches!(f.submit(first, proposal("First")), Outcome::Pending));
    let (_, stale) = f.adapter.pending_decline(surface).unwrap().unwrap();
    f.account("b");
    let second = fixture_run("second", "run", |_| true);
    assert!(matches!(f.submit(second.clone(), proposal("Second")), Outcome::Pending));
    assert_eq!(f.adapter.decline_pending(surface, stale), Err(STALE));
    assert!(matches!(f.status(&second), Outcome::Pending));
}
