use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use futures::future::BoxFuture;
use tokio::sync::Semaphore;

use super::*;
use crate::plans::Limit;
use crate::usage::report::{Reason, Status};
use crate::{Config, Host, Launch, LaunchRequest, ProcessEnd, Store};

struct TestHost {
    reads: AtomicUsize,
    rotation_reads: AtomicUsize,
    started: Semaphore,
    replies: Arc<Semaphore>,
    finished: Arc<Semaphore>,
    used: AtomicUsize,
    empty: AtomicBool,
    panics: AtomicBool,
}

impl Host for TestHost {
    fn launch(&self, _: LaunchRequest) -> BoxFuture<'static, Result<Launch>> {
        panic!("the usage report must not launch a session")
    }
    fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        panic!("the usage report must not end a session")
    }
    fn price(&self, _: &str, _: &crate::Usage) -> Option<f64> {
        None
    }
    fn emit(&self, _: Emit) {}
    fn plans(&self) -> BoxFuture<'static, Vec<PlanUsage>> {
        self.rotation_reads.fetch_add(1, Ordering::SeqCst);
        self.read()
    }

    fn plans_for_usage_report(&self) -> BoxFuture<'static, Vec<PlanUsage>> {
        self.read()
    }
}

impl TestHost {
    fn read(&self) -> BoxFuture<'static, Vec<PlanUsage>> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.started.add_permits(1);
        assert!(!self.panics.load(Ordering::SeqCst), "private fake host failure");
        let empty = self.empty.load(Ordering::SeqCst);
        let used = self.used.load(Ordering::SeqCst);
        let replies = self.replies.clone();
        let finished = self.finished.clone();
        Box::pin(async move {
            replies.acquire().await.expect("the fake host can reply").forget();
            finished.add_permits(1);
            if empty {
                return vec![];
            }
            vec![PlanUsage {
                signed_in: true,
                limits: vec![Limit {
                    label: "Session".into(),
                    models: vec![],
                    used_percent: used as f64,
                    resets_at: Some(crate::now_ms() + 3_600_000),
                }],
                ..PlanUsage::signed_out(SessionAgent::Codex, None)
            }]
        })
    }
}

fn workbench() -> (Workbench, Arc<TestHost>) {
    let host = Arc::new(TestHost {
        reads: AtomicUsize::new(0),
        rotation_reads: AtomicUsize::new(0),
        started: Semaphore::new(0),
        replies: Arc::new(Semaphore::new(0)),
        finished: Arc::new(Semaphore::new(0)),
        used: AtomicUsize::new(100),
        empty: AtomicBool::new(false),
        panics: AtomicBool::new(false),
    });
    let workbench = Workbench::attach(
        Store::in_memory().expect("open the test store"),
        host.clone(),
        Config::default(),
    )
    .expect("attach a test workbench");
    (workbench, host)
}

#[tokio::test(start_paused = true)]
async fn an_empty_host_read_keeps_the_login_list_and_counts_toward_the_cooldown() {
    let (workbench, host) = workbench();
    host.replies.add_permits(1);
    assert_eq!(codex(&workbench).await, Status::Exhausted);
    tokio::time::advance(REPORT_COOLDOWN).await;
    host.empty.store(true, Ordering::SeqCst);
    host.replies.add_permits(1);
    assert_eq!(codex(&workbench).await, Status::Exhausted);
    assert_eq!(codex(&workbench).await, Status::Exhausted);
    assert_eq!(host.reads.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn a_hung_host_times_out_once_for_all_waiters_and_keeps_cached_usage() {
    let (workbench, host) = workbench();
    host.replies.add_permits(1);
    assert_eq!(codex(&workbench).await, Status::Exhausted);
    tokio::time::advance(REPORT_COOLDOWN).await;
    let before = Instant::now();
    let report = || workbench.usage_report(Some(SessionAgent::Codex), None, None);
    let (first, second) = tokio::time::timeout(Duration::from_secs(31), async { tokio::join!(report(), report()) })
        .await
        .expect("reports return within their deadline");
    assert_eq!(before.elapsed(), Duration::from_secs(30));
    for report in [first, second, report().await] {
        let row = &report.expect("report cached usage").agents[0];
        assert_eq!(row.status, Status::Exhausted);
        assert!(row.note.as_deref().unwrap_or_default().contains("timed out"));
    }
    assert_eq!(host.reads.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn a_report_worker_survives_a_cancelled_waiter_and_remains_single_flight_past_cooldown() {
    let (workbench, host) = workbench();
    host.used.store(5, Ordering::SeqCst);
    let first = tokio::spawn({
        let workbench = workbench.clone();
        async move { codex(&workbench).await }
    });
    host.started.acquire().await.expect("the read started").forget();
    first.abort();
    assert!(first.await.expect_err("the first waiter was cancelled").is_cancelled());
    tokio::time::advance(REPORT_TIMEOUT + Duration::from_secs(1)).await;
    workbench
        .usage_report(Some(SessionAgent::Codex), None, None)
        .await
        .expect("finish the first timeout");
    tokio::time::advance(REPORT_COOLDOWN + Duration::from_secs(1)).await;

    let before = Instant::now();
    let timed_out = tokio::time::timeout(
        Duration::from_secs(1),
        workbench.usage_report(Some(SessionAgent::Codex), None, None),
    )
    .await
    .expect("do not wait for another read")
    .expect("read the report while the original worker still runs");
    assert_eq!(host.reads.load(Ordering::SeqCst), 1);
    assert_eq!(before.elapsed(), Duration::ZERO);
    assert!(
        timed_out.agents[0]
            .note
            .as_deref()
            .is_some_and(|note| note.contains("timed out"))
    );

    host.replies.add_permits(1);
    tokio::time::timeout(Duration::from_secs(1), host.finished.acquire())
        .await
        .expect("the original worker delivered its reply")
        .expect("the host can signal completion")
        .forget();
    let recovered = workbench
        .usage_report(Some(SessionAgent::Codex), None, None)
        .await
        .expect("read the late result");
    assert_eq!(recovered.agents[0].status, Status::Ok);
    assert!(recovered.agents[0].note.is_none());
    assert_eq!(host.reads.load(Ordering::SeqCst), 1);

    tokio::time::advance(REPORT_COOLDOWN).await;
    host.used.store(100, Ordering::SeqCst);
    host.replies.add_permits(1);
    assert_eq!(codex(&workbench).await, Status::Exhausted);
    assert_eq!(host.reads.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn a_panicking_host_records_one_attempt_without_exposing_the_panic() {
    let (workbench, host) = workbench();
    host.panics.store(true, Ordering::SeqCst);
    for _ in 0..2 {
        let report = workbench
            .usage_report(Some(SessionAgent::Codex), None, None)
            .await
            .expect("report known usage");
        assert_eq!(report.agents[0].status, Status::Unknown(Reason::NotRead));
        let json = serde_json::to_string(&report).expect("serialize the report");
        assert!(json.contains("usage read failed"));
        assert!(!json.contains("private fake host failure"));
    }
    assert_eq!(host.reads.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn an_empty_result_keeps_the_previous_timeout_note() {
    let (workbench, host) = workbench();
    host.empty.store(true, Ordering::SeqCst);
    let before = workbench
        .usage_report(Some(SessionAgent::Codex), None, None)
        .await
        .expect("report after the read times out");
    assert!(
        before.agents[0]
            .note
            .as_deref()
            .is_some_and(|note| note.contains("timed out"))
    );
    host.replies.add_permits(1);
    tokio::time::timeout(Duration::from_secs(1), host.finished.acquire())
        .await
        .expect("the host returns its empty result")
        .expect("the host can signal completion")
        .forget();
    let after = workbench
        .usage_report(Some(SessionAgent::Codex), None, None)
        .await
        .expect("report after the empty read");
    assert_eq!(after.agents[0].note, before.agents[0].note);
    assert!(
        after.agents[0]
            .note
            .as_deref()
            .is_some_and(|note| note.starts_with("A previous usage read timed out"))
    );
    assert_eq!(host.reads.load(Ordering::SeqCst), 1);
}

fn reading(agent: SessionAgent, label: &str, used: f64, at: Option<i64>) -> PlanUsage {
    PlanUsage {
        signed_in: true,
        fetched_at: at,
        limits: vec![Limit {
            label: label.into(),
            models: vec![],
            used_percent: used,
            resets_at: None,
        }],
        ..PlanUsage::signed_out(agent, None)
    }
}

#[test]
fn overlapping_completions_feed_the_book_and_the_last_nonempty_batch_owns_the_list() {
    let usage = Usage::default();
    let earlier = std::time::Instant::now();
    let later = earlier + Duration::from_millis(1);
    usage.accept(
        &[
            reading(SessionAgent::Claude, "Weekly", 90., Some(200)),
            reading(SessionAgent::Antigravity, "Weekly", 10., None),
        ],
        later,
    );
    let mut both = reading(SessionAgent::Claude, "Session", 10., Some(100));
    both.limits.push(Limit {
        label: "Weekly".into(),
        ..both.limits[0].clone()
    });
    usage.accept(&[both], earlier);
    let state = usage.state();
    let readings = state.book.readings(&state.plans);
    assert_eq!(readings.len(), 1);
    assert_eq!(
        readings[0]
            .limits
            .iter()
            .map(|read| read.limit.used_percent)
            .collect::<Vec<_>>(),
        [10., 90.]
    );
}

#[test]
fn reset_keeps_later_session_and_undated_probe_evidence_for_that_login() {
    let usage = Usage::default();
    let boundary = ResetBoundary::capture();
    let before = boundary.started - Duration::from_millis(1);
    usage.accept_at(&[reading(SessionAgent::Codex, "Session", 100., None)], before, before);
    let after = boundary.started + Duration::from_millis(1);
    usage.accept_at(&[reading(SessionAgent::Codex, "Session", 5., None)], after, after);
    let weekly = reading(SessionAgent::Codex, "Weekly", 10., None).limits;
    usage.state().book.reported(&PlanReport {
        agent: SessionAgent::Codex,
        account: None,
        at: boundary.at + 1,
        limits: weekly,
        snapshot: None,
    });
    usage.forget(SessionAgent::Codex, None, boundary);
    let state = usage.state();
    let readings = state.book.readings(&state.plans);
    assert_eq!(
        readings[0]
            .limits
            .iter()
            .map(|read| read.limit.used_percent)
            .collect::<Vec<_>>(),
        [5., 10.]
    );
}

#[test]
fn a_reset_drops_older_evidence_for_just_that_login_in_an_inflight_batch() {
    let usage = Usage::default();
    let boundary = ResetBoundary::capture();
    let started = boundary.started - Duration::from_millis(1);
    usage.forget(SessionAgent::Codex, None, boundary);
    let mut extra = reading(SessionAgent::Codex, "Session", 20., None);
    extra.account = Some("a_1".into());
    usage.accept(&[reading(SessionAgent::Codex, "Session", 100., None), extra], started);
    let state = usage.state();
    let readings = state.book.readings(&state.plans);
    assert!(readings[0].limits.is_empty());
    assert_eq!(readings[1].limits[0].limit.used_percent, 20.);
}

#[test]
fn reset_recovers_a_same_window_decrease_that_the_old_window_hid() {
    let (workbench, _) = workbench();
    let usage = &workbench.inner.usage;
    let mut plan = reading(SessionAgent::Codex, "Session", 100., None);
    plan.limits[0].resets_at = Some(crate::now_ms() + 3_600_000);
    let before = std::time::Instant::now() - Duration::from_millis(1);
    usage.accept_at(std::slice::from_ref(&plan), before, before);
    let boundary = workbench.begin_plan_usage_reset(plan.agent, &plan.account);
    plan.limits[0].used_percent = 5.;
    let after = boundary.started + Duration::from_millis(1);
    usage.accept_at(std::slice::from_ref(&plan), after, after);
    workbench.report_plan(PlanReport {
        agent: plan.agent,
        account: None,
        at: boundary.at + 1,
        limits: reading(plan.agent, "Weekly", 20., None).limits,
        snapshot: None,
    });
    assert_eq!(
        usage.state().book.shown(std::slice::from_ref(&plan))[0].limits[0].used_percent,
        100.
    );
    workbench.forget_plan_usage_before(plan.agent, None, boundary);
    let state = usage.state();
    let rows = state.book.readings(&state.plans);
    assert_eq!(
        rows[0]
            .limits
            .iter()
            .map(|read| read.limit.used_percent)
            .collect::<Vec<_>>(),
        [5., 20.]
    );
}

#[tokio::test(start_paused = true)]
async fn active_uses_rotation_for_the_requested_model() {
    let (workbench, host) = workbench();
    let mut own = reading(SessionAgent::Claude, "Weekly · Fable", 100., None);
    own.limits.push(Limit {
        label: "Weekly".into(),
        models: vec![],
        used_percent: 5.,
        resets_at: None,
    });
    let mut extra = reading(SessionAgent::Claude, "Weekly · Fable", 10., None);
    extra.account = Some("a_1".into());
    let plans = [own, extra];
    workbench.checked_plans(&plans);
    workbench.inner.usage.accept(&plans, std::time::Instant::now());
    for (model, active) in [("claude-fable-5-2", "a_1"), ("claude-opus-5-5", "own")] {
        let report = workbench
            .usage_report(Some(SessionAgent::Claude), Some(model), None)
            .await
            .expect("report known usage");
        assert_eq!(
            report
                .agents
                .iter()
                .find(|row| row.active)
                .expect("an active account")
                .account,
            active
        );
    }
    assert_eq!(host.reads.load(Ordering::SeqCst), 0);
}

fn subscription_session(
    workbench: &Workbench,
    agent: SessionAgent,
    model: Option<&str>,
) -> (crate::store::ThreadRecord, Arc<crate::Live>) {
    use crate::driver::{Out, Protocol, Say};

    struct Silent;
    impl Protocol for Silent {
        fn open(&mut self) -> Vec<Out> {
            vec![]
        }
        fn say(&mut self, _: Say) -> Vec<Out> {
            vec![]
        }
        fn read(&mut self, _: &str) -> Vec<Out> {
            vec![]
        }
    }

    let mut thread = crate::store::test_record("t_refused", &workbench.config().scope);
    thread.summary.agent = agent;
    thread.summary.via = Via::Subscription;
    thread.summary.model = model.map(str::to_owned);
    workbench
        .store()
        .insert_thread(&thread)
        .expect("save the refused thread");
    let (live, _) = crate::test_live::test_live(Silent);
    workbench
        .inner
        .live
        .lock()
        .expect("access the live producer registry")
        .insert(thread.summary.id.clone(), live.clone());
    (thread, live)
}

#[tokio::test(start_paused = true)]
async fn a_refusal_keeps_its_reset_when_rotation_offers_an_alternate_account() {
    use crate::driver::Out;

    let (workbench, _) = workbench();
    let resets_at = crate::now_ms() + 3_600_000;
    let (thread, live) = subscription_session(&workbench, SessionAgent::Claude, Some("claude-fable-5-2"));
    let mut own = reading(SessionAgent::Claude, "Weekly", 65., None);
    own.limits[0].resets_at = Some(resets_at);
    let mut extra = reading(SessionAgent::Claude, "Weekly", 5., None);
    extra.account = Some("a_1".into());
    let plans = [own, extra];
    workbench.checked_plans(&plans);
    workbench.inner.usage.accept(&plans, std::time::Instant::now());
    workbench
        .handle(
            &thread.summary.id,
            &live,
            Out::RateLimit {
                session: None,
                weekly: None,
                session_resets: None,
                weekly_resets: None,
                refused: true,
                resets_at: Some(resets_at),
            },
        )
        .expect("handle the rate-limit refusal");
    assert_eq!(
        workbench
            .limit_stop(&thread.summary.id, Some(resets_at))
            .expect("compute the existing rotation stop")
            .resets_at,
        None
    );
    let report = workbench
        .usage_report(Some(SessionAgent::Claude), Some("claude-fable-5-2"), None)
        .await
        .expect("report the refusal");
    assert_eq!(report.agents[0].status, Status::Exhausted);
    assert_eq!(
        report.agents[0].resets_at.expect("a retained reset").timestamp_millis(),
        resets_at
    );
    assert_eq!(report.agents[1].status, Status::Ok);
}

#[tokio::test(start_paused = true)]
async fn a_refusal_binds_to_the_window_in_the_refusing_event() {
    use crate::driver::Out;

    let (workbench, _) = workbench();
    let (thread, live) = subscription_session(&workbench, SessionAgent::Claude, Some("claude-fable-5-2"));
    let at = crate::now_ms();
    let resets_at = Some(at + 3_600_000);
    let mut plan = reading(thread.summary.agent, "Session", 90., Some(at - 1000));
    plan.limits[0].resets_at = resets_at;
    plan.limits.push(Limit {
        label: "Weekly".into(),
        used_percent: 40.,
        ..plan.limits[0].clone()
    });
    let usage = &workbench.inner.usage;
    usage.accept(&[plan], std::time::Instant::now());
    workbench
        .handle(
            &thread.summary.id,
            &live,
            Out::RateLimit {
                session: Some(20.),
                weekly: Some(100.),
                session_resets: resets_at,
                weekly_resets: resets_at,
                refused: true,
                resets_at,
            },
        )
        .expect("handle the provider refusal");
    let mut session = reading(thread.summary.agent, "Session", 5., None).limits;
    session[0].resets_at = resets_at;
    workbench.report_plan(PlanReport {
        agent: thread.summary.agent,
        account: None,
        at: crate::now_ms() + 1,
        limits: session,
        snapshot: None,
    });
    let state = usage.state();
    let stop = state
        .stops
        .for_login(&(thread.summary.agent, None))
        .next()
        .expect("the live refusal");
    assert_eq!(stop.window_label.as_deref(), Some("Weekly"));
    assert!(!stop.cleared);
}

#[tokio::test(start_paused = true)]
async fn an_undated_codex_probe_cannot_clear_an_unknown_window_refusal() {
    use crate::driver::Out;

    let (workbench, _) = workbench();
    let (thread, live) = subscription_session(&workbench, SessionAgent::Codex, None);
    let probe = reading(thread.summary.agent, "Session", 5., None);
    workbench
        .handle(
            &thread.summary.id,
            &live,
            Out::RateLimit {
                session: None,
                weekly: None,
                session_resets: None,
                weekly_resets: None,
                refused: true,
                resets_at: None,
            },
        )
        .expect("handle the refusal with no window");
    workbench
        .inner
        .usage
        .accept(std::slice::from_ref(&probe), std::time::Instant::now());
    assert_eq!(codex(&workbench).await, Status::Exhausted);
    workbench.report_plan(PlanReport {
        agent: probe.agent,
        account: None,
        at: crate::now_ms() + 1,
        limits: probe.limits,
        snapshot: None,
    });
    assert_eq!(codex(&workbench).await, Status::Ok);
}

async fn codex(workbench: &Workbench) -> Status {
    workbench
        .usage_report(Some(SessionAgent::Codex), None, None)
        .await
        .expect("read Codex usage")
        .agents[0]
        .status
}

#[tokio::test(start_paused = true)]
async fn concurrent_reports_share_one_host_read_and_all_filters_share_the_cooldown() {
    let (workbench, host) = workbench();
    let first = tokio::spawn({
        let wb = workbench.clone();
        async move { codex(&wb).await }
    });
    let second = tokio::spawn({
        let wb = workbench.clone();
        async move {
            wb.usage_report(Some(SessionAgent::Claude), Some("opus"), None)
                .await
                .expect("read Claude usage")
        }
    });
    host.started.acquire().await.expect("the first probe starts").forget();
    assert_eq!(host.reads.load(Ordering::SeqCst), 1);
    assert!(!first.is_finished());
    assert!(!second.is_finished());

    host.replies.add_permits(1);
    assert_eq!(first.await.expect("join the first reader"), Status::Exhausted);
    assert_eq!(
        second.await.expect("join the second reader").agents[0].status,
        Status::Unknown(Reason::NotRead)
    );
    tokio::time::advance(REPORT_COOLDOWN - Duration::from_secs(1)).await;
    assert_eq!(codex(&workbench).await, Status::Exhausted);
    assert_eq!(host.reads.load(Ordering::SeqCst), 1);

    tokio::time::advance(Duration::from_secs(1)).await;
    host.replies.add_permits(1);
    assert_eq!(codex(&workbench).await, Status::Exhausted);
    assert_eq!(host.reads.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn reset_drops_the_old_window_and_discards_a_pre_reset_read_in_flight() {
    let (workbench, host) = workbench();
    host.replies.add_permits(1);
    assert_eq!(codex(&workbench).await, Status::Exhausted);

    let rotation = tokio::spawn({
        let wb = workbench.clone();
        async move { wb.read_plans_for_rotation().await }
    });
    host.started
        .acquire_many(2)
        .await
        .expect("the first report and the rotation probe start")
        .forget();
    assert_eq!(host.reads.load(Ordering::SeqCst), 2);
    workbench.forget_plan_usage(SessionAgent::Codex, None);
    host.replies.add_permits(1);
    assert_eq!(
        rotation.await.expect("join the rotation reader")[0].limits[0].used_percent,
        100.0
    );
    assert_eq!(codex(&workbench).await, Status::Unknown(Reason::NotRead));
    assert_eq!(host.reads.load(Ordering::SeqCst), 2);

    tokio::time::advance(REPORT_COOLDOWN).await;
    host.used.store(5, Ordering::SeqCst);
    host.replies.add_permits(1);
    assert_eq!(codex(&workbench).await, Status::Ok);
    assert_eq!(host.reads.load(Ordering::SeqCst), 3);
}

#[tokio::test(start_paused = true)]
async fn a_reset_ends_the_old_stop_and_a_later_refusal_can_stop_the_login_again() {
    use crate::event::{LimitStop, ThreadStatus, TurnStatus, WbEvent};

    let (workbench, host) = workbench();
    let at = crate::now_ms();
    let mut thread = crate::store::test_record("t_stopped", &workbench.config().scope);
    thread.summary.agent = SessionAgent::Codex;
    thread.summary.via = Via::Subscription;
    thread.summary.status = ThreadStatus::Error;
    thread.summary.limited = Some(LimitStop {
        resets_at: Some(at + 3_600_000),
        scheduled: false,
    });
    let id = &thread.summary.id;
    let turn = |turn_id: &str| WbEvent::TurnEnd {
        turn_id: turn_id.into(),
        status: TurnStatus::Error,
        cost_usd: None,
        duration_ms: 1000,
        error: None,
        cursor: None,
    };
    {
        let store = workbench.store();
        store.insert_thread(&thread).expect("save the stopped session");
        store
            .append(id, at - 1_000, &turn("old"))
            .expect("save an old refused turn");
    }
    host.used.store(5, Ordering::SeqCst);
    host.replies.add_permits(1);
    assert_eq!(codex(&workbench).await, Status::Exhausted);

    workbench.forget_plan_usage(SessionAgent::Codex, None);
    assert_eq!(codex(&workbench).await, Status::Unknown(Reason::NotRead));
    workbench
        .store()
        .append(id, crate::now_ms() + 1, &turn("new"))
        .expect("save a refusal after the reset");
    assert_eq!(codex(&workbench).await, Status::Exhausted);
}

#[tokio::test(start_paused = true)]
async fn reports_use_the_report_reader_and_rotation_uses_the_regular_reader() {
    let (workbench, host) = workbench();
    host.replies.add_permits(2);

    assert_eq!(codex(&workbench).await, Status::Exhausted);
    assert_eq!(host.reads.load(Ordering::SeqCst), 1);
    assert_eq!(host.rotation_reads.load(Ordering::SeqCst), 0);

    assert_eq!(workbench.read_plans_for_rotation().await.len(), 1);
    assert_eq!(host.reads.load(Ordering::SeqCst), 2);
    assert_eq!(host.rotation_reads.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn a_usage_report_omits_refusals_recorded_in_another_scope() {
    let (workbench, _) = workbench();
    let (thread, _) = subscription_session(&workbench, SessionAgent::Codex, None);
    let mut plan = reading(SessionAgent::Codex, "Session", 25., None);
    let at = crate::now_ms();
    plan.limits[0].resets_at = Some(at + 3_600_000);
    workbench.inner.usage.accept(&[plan], std::time::Instant::now());
    workbench.record_plan_refusal(&thread.summary, None, at, None);

    assert_eq!(codex(&workbench).await, Status::Exhausted);
    workbench.set_scope("gw|other-org");
    assert_eq!(codex(&workbench).await, Status::Ok);
}

struct NoMachine;

impl crate::api::Machine for NoMachine {
    fn tool_path(&self) -> String {
        String::new()
    }
    fn home(&self) -> Result<std::path::PathBuf> {
        Err("no home".into())
    }
    fn agent(&self, agent: SessionAgent) -> crate::api::AgentInfo {
        crate::api::AgentInfo {
            agent,
            path: None,
            version: None,
            models: None,
            problem: None,
        }
    }
    fn subscriptions_allowed(&self) -> BoxFuture<'static, bool> {
        Box::pin(async { false })
    }
}

/// The app sends `wb_plans` to a host whose hello names the feature: it gets the host's own reading back.
#[tokio::test]
async fn a_host_that_names_plan_usage_answers_wb_plans_with_its_reading() {
    let (workbench, host) = workbench();
    assert!(workbench.features().iter().any(|f| f == crate::plans::FEATURE));
    host.used.store(42, Ordering::SeqCst);
    host.replies.add_permits(1);
    let api = crate::api::Api::new(workbench, Arc::new(NoMachine));
    let answer = api
        .call("wb_plans", serde_json::json!({}))
        .await
        .expect("wb_plans answered");
    let plans: Vec<PlanUsage> = serde_json::from_value(answer).expect("plans");
    assert_eq!(plans.len(), 1);
    assert!(plans[0].signed_in);
    assert_eq!(plans[0].limits[0].used_percent, 42.);
}
