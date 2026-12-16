use super::*;
use crate::usage::report::{Reason, Status};

struct Fixture {
    root: tempfile::TempDir,
    programs: HashMap<SessionAgent, PathBuf>,
    env: HashMap<String, String>,
    accounts: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("fixture folder");
        let program = root.path().join("fake-claude");
        std::fs::write(&program, b"stand-in path").expect("program fixture");
        let accounts = root.path().join("accounts");
        std::fs::create_dir_all(accounts.join("claude/a_123")).expect("extra profile");
        Self {
            root,
            programs: HashMap::from([(SessionAgent::Claude, program)]),
            env: HashMap::new(),
            accounts,
        }
    }

    fn inputs(&self) -> ProbeInputs<'_> {
        ProbeInputs {
            programs: &self.programs,
            accounts: Some(&self.accounts),
            home: self.root.path(),
            env: &self.env,
        }
    }

    fn render(&self, round: Round, notes: Vec<&str>) -> UsageReport {
        render_report(
            round,
            &self.inputs(),
            &Inventory::from([(SessionAgent::Claude, Installation::Installed)]),
            Some(SessionAgent::Claude),
            None,
            notes,
        )
    }
}

#[tokio::test(start_paused = true)]
async fn a_timed_out_own_login_stays_in_front_of_the_extra_reading() {
    let fixture = Fixture::new();
    let agent = SessionAgent::Claude;
    let extra = (agent, Some("a_123".into()));
    let profile = fixture.accounts.join("claude/a_123");
    let revision = fixture
        .inputs()
        .revision(&extra, Some(&profile))
        .expect("extra login revision");
    let mut plan = PlanUsage::signed_out(agent, extra.1.clone());
    plan.no_reading = Some(crate::plans::NoReading::SignedOut);
    let reads = PlanReads {
        logins: vec![(agent, None), extra.clone()],
        probes: vec![Box::pin(std::future::pending()), Box::pin(async move { plan })],
    };
    let mut round = Round::reserved();
    let before = Instant::now();
    collect_round(&mut round, reads, &HashMap::from([(extra, revision)])).await;
    assert_eq!(Instant::now() - before, ROUND_TIMEOUT);
    assert!(round.timed_out);
    assert_eq!(round.plans.len(), 1);
    let report = fixture.render(round, vec![]);
    assert_eq!(report.agents[0].account, "own");
    assert_eq!(report.agents[0].status, Status::Unknown(Reason::NotRead));
    assert!(report.agents[0].limits.is_empty());
    assert_eq!(report.agents[1].account, "a_123");
    assert_eq!(report.agents[1].status, Status::Unknown(Reason::SignedOut));
}

#[tokio::test(start_paused = true)]
async fn lock_timeout_and_reservation_leave_all_expected_logins_unread() {
    let fixture = Fixture::new();
    let dir = fixture.root.path().join("usage");
    let held = cache::lock(&dir, Instant::now() + ROUND_TIMEOUT)
        .await
        .expect("first lock");
    let mut notes = Vec::new();
    let round = read_round(&dir, &fixture.inputs(), &mut notes).await;
    assert_eq!(notes, [CACHE_BUSY]);
    assert!(!round.finished());
    let report = fixture.render(round, notes);
    assert_eq!(report.agents.len(), 2);
    assert_eq!(report.agents[0].account, "own");
    assert_eq!(report.agents[1].account, "a_123");
    for row in report.agents {
        assert_eq!(row.status, Status::Unknown(Reason::NotRead));
        assert!(row.limits.is_empty());
        assert!(
            row.note
                .expect("missing reading note")
                .contains("No quota probe completed")
        );
    }
    drop(held);

    cache::write(&dir, &Round::reserved()).expect("save a reservation");
    let mut notes = Vec::new();
    let round = read_round(&dir, &fixture.inputs(), &mut notes).await;
    assert!(!round.finished());
    assert!(round.checked_at().is_none());
    assert!(notes[0].contains("did not finish"));
    assert!(
        fixture
            .render(round, notes)
            .agents
            .iter()
            .all(|row| row.status == Status::Unknown(Reason::NotRead))
    );
}
