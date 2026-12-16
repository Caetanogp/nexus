use serde_json::json;

use super::*;
use crate::plan_book::{PlanBook, PlanReport};
#[cfg(feature = "grok")]
use crate::plans::PlanSource;
use crate::plans::{PlanUsage, Resets};

const NOW: i64 = 100_000;
const RESET: i64 = 150_000;

fn now() -> DateTime<Utc> {
    DateTime::from_timestamp_millis(NOW).expect("test time")
}

fn limit(label: &str, used: f64, resets_at: Option<i64>) -> Limit {
    Limit {
        label: label.into(),
        models: Vec::new(),
        used_percent: used,
        resets_at,
    }
}

fn plan(agent: SessionAgent, limits: Vec<Limit>) -> PlanUsage {
    PlanUsage {
        limits,
        active: true,
        signed_in: true,
        email: Some("private@example.com".into()),
        ..PlanUsage::signed_out(agent, None)
    }
}

fn show(book: &PlanBook, plan: &PlanUsage, model: Option<&str>, via: Option<Via>) -> AgentUsage {
    report(
        &book.readings(std::slice::from_ref(plan)),
        now(),
        ReportOptions {
            agent: Some(plan.agent),
            model,
            via,
            subsessions: SubsessionAgents::default(),
            inventory: None,
            stops: &Stops::new(),
        },
    )
    .agents
    .remove(0)
}

#[test]
fn classifies_each_threshold_and_skips_expired_windows_individually() {
    let book = PlanBook::default();
    for (used, status) in [(84.0, Status::Ok), (85.0, Status::Low), (100.0, Status::Exhausted)] {
        let plan = plan(
            SessionAgent::Codex,
            vec![limit("Session", 100.0, Some(NOW)), limit("Weekly", used, Some(RESET))],
        );
        let row = show(&book, &plan, None, None);
        assert_eq!((row.status, row.left_percent), (status, Some(100.0 - used)));
    }
    let expired = plan(SessionAgent::Codex, vec![limit("Weekly", 100.0, Some(NOW))]);
    assert_eq!(
        show(&book, &expired, None, None).status,
        Status::Unknown(Reason::Expired)
    );
}

#[test]
fn maps_typed_reasons_without_exposing_errors() {
    let book = PlanBook::default();
    for (read, reason) in [
        (NoReading::SignedOut, Reason::SignedOut),
        (NoReading::ApiKey, Reason::ApiKey),
        (NoReading::Unsupported, Reason::Unsupported),
        (NoReading::Failed, Reason::Failed),
    ] {
        let plan = PlanUsage {
            no_reading: Some(read),
            error: Some("private error at /home/person/secret".into()),
            plan: Some("enterprise@example.com".into()),
            ..plan(SessionAgent::Claude, vec![])
        };
        let row = show(&book, &plan, None, None);
        assert_eq!(row.status, Status::Unknown(reason));
        let wire = serde_json::to_string(&row).expect("serialize the usage row");
        assert!(!wire.contains("@example.com"));
        assert!(!wire.contains("/home/person/secret"));
        assert!(!wire.contains("private error"));
    }
}

#[test]
fn never_outputs_a_google_cloud_project() {
    let plan = PlanUsage {
        google_cloud: true,
        plan: Some("Google Cloud · example-project-private".into()),
        ..plan(SessionAgent::Antigravity, vec![])
    };
    let row = show(&PlanBook::default(), &plan, None, None);
    assert_eq!(row.status, Status::Unknown(Reason::GoogleCloud));
    assert_eq!(row.plan, Some("Google Cloud"));
    assert!(
        !serde_json::to_string(&row)
            .expect("serialize the usage row")
            .contains("example-project-private")
    );
}

#[test]
fn reports_only_installs_the_inventory_knows_about() {
    let inventory = Inventory::from([
        (SessionAgent::Claude, Installation::NotInstalled),
        (SessionAgent::Codex, Installation::Installed),
    ]);
    for (agent, inventory, reason) in [
        (SessionAgent::Claude, Some(&inventory), Reason::NotInstalled),
        (SessionAgent::Claude, None, Reason::NotRead),
        (SessionAgent::Codex, Some(&inventory), Reason::NotRead),
        (SessionAgent::Nexus, None, Reason::NoReader),
        (SessionAgent::Acp, None, Reason::NoReader),
    ] {
        let report = report(
            &[],
            now(),
            ReportOptions {
                agent: Some(agent),
                model: None,
                via: None,
                subsessions: SubsessionAgents::default(),
                inventory,
                stops: &Stops::new(),
            },
        );
        assert_eq!(report.agents.len(), 1);
        assert_eq!(report.agents[0].status, Status::Unknown(reason));
        assert_eq!(
            serde_json::to_value(&report).expect("serialize the report")["agents"][0]["agent"],
            agent.as_str()
        );
    }
}

#[test]
fn plan_only_agents_keep_their_payer_on_a_nexus_route() {
    for (agent, payer, status) in [
        (SessionAgent::Claude, Payer::Nexus, Status::Ok),
        (SessionAgent::Antigravity, Payer::Plan, Status::Exhausted),
    ] {
        let plan = plan(agent, vec![limit("Weekly", 100.0, None)]);
        let row = show(&PlanBook::default(), &plan, None, Some(Via::Nexus));
        assert_eq!((row.payer, row.status), (payer, status));
        assert_eq!(row.note.is_some(), payer == Payer::Nexus);
    }
}

#[test]
fn a_stop_applies_to_its_login_until_it_expires() {
    let own = plan(SessionAgent::Codex, vec![]);
    let extra = PlanUsage {
        account: Some("a_123".into()),
        ..own.clone()
    };
    let plans = [own, extra];
    let book = PlanBook::default();
    let readings = book.readings(&plans);
    for (at, status) in [(RESET, Status::Exhausted), (NOW, Status::Unknown(Reason::NotRead))] {
        let stops = Stops::from([(
            (SessionAgent::Codex, Some("a_123".into())),
            DateTime::from_timestamp_millis(at).expect("test reset time"),
        )]);
        let options = ReportOptions {
            agent: Some(SessionAgent::Codex),
            model: None,
            via: Some(Via::Subscription),
            subsessions: SubsessionAgents::default().with(SessionAgent::Codex, false),
            inventory: None,
            stops: &stops,
        };
        let report = report(&readings, now(), options);
        assert_eq!(report.agents[0].status, Status::Unknown(Reason::NotRead));
        assert_eq!(report.agents[1].status, status);
        assert_eq!(report.agents[1].account, "a_123");
        assert!(!report.agents[1].subsessions);
    }
}

#[test]
fn a_model_matches_antigravity_groups_without_falling_back() {
    let group = |label, model: &str, used| Limit {
        models: vec![model.into()],
        ..limit(label, used, Some(RESET))
    };
    let plan = plan(
        SessionAgent::Antigravity,
        vec![
            group("Weekly · Gemini", "Gemini 3.8 Flash", 20.0),
            group("Weekly · Claude", "Claude Opus 4.6", 100.0),
        ],
    );
    let book = PlanBook::default();
    let row = show(&book, &plan, Some("gemini-3.8-flash"), None);
    assert_eq!((row.status, row.limits.len()), (Status::Ok, 1));
    let row = show(&book, &plan, Some("unknown"), None);
    assert_eq!(row.status, Status::Unknown(Reason::ModelUnmatched));
    assert!(row.limits.is_empty());
    let note = row.note.expect("the report explains the usage status");
    assert!(note.contains("Weekly · Gemini"));
    assert!(note.contains("Weekly · Claude"));
}

#[test]
fn claude_model_weeks_use_the_scope_and_prefer_typed_models() {
    let plan = plan(
        SessionAgent::Claude,
        vec![
            limit("Weekly", 20.0, Some(RESET)),
            limit("Weekly · Fable", 100.0, Some(RESET)),
            Limit {
                models: vec!["Claude Sonnet".into()],
                ..limit("Weekly · Opus", 99.0, Some(RESET))
            },
        ],
    );
    let book = PlanBook::default();
    for (model, status) in [
        (None, Status::Ok),
        (Some("claude-fable-5-2"), Status::Exhausted),
        (Some("claude-sonnet-4-6"), Status::Low),
        (Some("claude-opus-4-6"), Status::Ok),
    ] {
        assert_eq!(show(&book, &plan, model, None).status, status, "{model:?}");
    }
}

#[test]
fn keeps_each_limits_origin_and_age_through_an_older_claude_cache_read() {
    let probe = PlanUsage {
        fetched_at: Some(NOW - 20_000),
        ..plan(
            SessionAgent::Claude,
            vec![limit("Session", 95.0, Some(RESET)), limit("Weekly", 50.0, Some(RESET))],
        )
    };
    let mut book = PlanBook::default();
    book.read(std::slice::from_ref(&probe));
    book.reported(&PlanReport {
        agent: probe.agent,
        account: None,
        limits: vec![limit("Session", 20.0, Some(RESET))],
        at: NOW - 5_000,
        snapshot: None,
    });
    book.read(std::slice::from_ref(&probe));
    let row = show(&book, &probe, None, None);
    assert_eq!(row.limits[0].used_percent, 20.0);
    assert_eq!(
        (row.limits[0].source, row.limits[0].age_s),
        (LimitSource::Session, Some(5))
    );
    assert_eq!(
        (row.limits[1].source, row.limits[1].age_s),
        (LimitSource::Probe, Some(20))
    );

    let unavailable = PlanUsage {
        unavailable: true,
        limits: vec![],
        ..probe
    };
    book.read(std::slice::from_ref(&unavailable));
    let row = show(&book, &unavailable, None, None);
    assert_eq!(row.limits[0].age_s, Some(5));
    assert!(
        row.note
            .expect("the report explains the usage status")
            .contains("last known readings")
    );
    assert_eq!(
        show(&PlanBook::default(), &unavailable, None, None).status,
        Status::Unknown(Reason::Unavailable)
    );
}

#[cfg(feature = "grok")]
#[test]
fn grok_uses_original_billing_time_and_marks_the_cached_snapshot() {
    let mut book = PlanBook::default();
    let live = PlanUsage {
        fetched_at: Some(NOW - 40_000),
        ..plan(SessionAgent::Grok, vec![limit("Weekly", 15.0, Some(RESET))])
    };
    let fallback = PlanUsage {
        source: PlanSource::Cached {
            checked_at: NOW - 5_000,
        },
        ..live.clone()
    };
    let empty = PlanUsage::signed_out(SessionAgent::Grok, None);
    for (snapshot, source) in [(live, LimitSource::Session), (fallback, LimitSource::Probe)] {
        book.reported(&PlanReport {
            agent: SessionAgent::Grok,
            account: None,
            limits: snapshot.limits.clone(),
            at: NOW - 1_000,
            snapshot: Some(Box::new(snapshot)),
        });
        let row = show(&book, &empty, None, None);
        assert_eq!((row.limits[0].source, row.limits[0].age_s), (source, Some(40)));
        assert_eq!(
            row.note.is_some_and(|note| note.contains("cache")),
            source == LimitSource::Probe
        );
    }
}

#[test]
fn golden_report_wire_format_has_null_times_for_an_undated_probe() {
    let plan = PlanUsage {
        plan: Some("plus".into()),
        resets: Some(Resets {
            available: 2,
            expires_at: None,
        }),
        ..plan(SessionAgent::Codex, vec![limit("Session", 85.0, Some(RESET))])
    };
    let book = PlanBook::default();
    let report = report(
        &book.readings(&[plan]),
        now(),
        ReportOptions {
            agent: Some(SessionAgent::Codex),
            model: None,
            via: None,
            subsessions: SubsessionAgents::default().with(SessionAgent::Codex, true),
            inventory: None,
            stops: &Stops::new(),
        },
    );
    let json = serde_json::to_value(report).expect("serialize the report");
    assert_eq!(
        json,
        json!({
            "checked_at": "1970-01-01T00:01:40Z",
            "agents": [{
                "agent": "codex",
                "account": "own",
                "plan": "plus",
                "active": true,
                "payer": "plan",
                "subsessions": true,
                "status": "low",
                "left_percent": 15.0,
                "resets_at": "1970-01-01T00:02:30Z",
                "limits": [{
                    "label": "Session",
                    "models": [],
                    "used_percent": 85.0,
                    "left_percent": 15.0,
                    "resets_at": "1970-01-01T00:02:30Z",
                    "source": "probe_undated",
                    "fetched_at": null,
                    "age_s": null
                }],
                "resets_available": 2
            }]
        })
    );
}

#[test]
fn uses_the_composers_rounded_thresholds() {
    for (used, status, left) in [(84.5, Status::Low, 15.), (99.5, Status::Exhausted, 0.)] {
        let plan = plan(SessionAgent::Codex, vec![limit("Session", used, Some(RESET))]);
        let row = show(&PlanBook::default(), &plan, None, None);
        assert_eq!((row.status, row.left_percent), (status, Some(left)));
    }
}

#[test]
fn nexus_always_resolves_to_its_own_route() {
    let plan = plan(SessionAgent::Nexus, vec![]);
    for via in [None, Some(Via::Subscription), Some(Via::Nexus)] {
        let row = show(&PlanBook::default(), &plan, None, via);
        assert_eq!(row.payer, Payer::Nexus);
        assert_eq!(
            row.status,
            if via.is_some() {
                Status::Ok
            } else {
                Status::Unknown(Reason::NoReader)
            }
        );
    }
}

#[test]
fn antigravity_without_a_model_lists_every_group_and_uses_the_one_with_most_left() {
    let group = |name: &str, used| Limit {
        models: vec![name.into()],
        ..limit(&format!("Weekly · {name}"), used, Some(RESET))
    };
    let plan = plan(
        SessionAgent::Antigravity,
        vec![group("Gemini", 100.), group("Claude", 5.)],
    );
    let row = show(&PlanBook::default(), &plan, None, None);
    assert_eq!(
        (row.status, row.left_percent, row.limits.len()),
        (Status::Ok, Some(95.), 2)
    );
    assert!(row.note.expect("group selection note").contains("most allowance left"));
}

#[test]
fn antigravity_compares_each_groups_tightest_live_window() {
    let grouped = |label: &str, models: &[&str], used, reset| Limit {
        models: models.iter().map(|name| (*name).into()).collect(),
        ..limit(label, used, Some(reset))
    };
    let plan = plan(
        SessionAgent::Antigravity,
        vec![
            grouped("Daily · Gemini", &["Gemini Flash", "Gemini Pro"], 10., RESET),
            grouped("Weekly · Gemini", &["Gemini Pro", "Gemini Flash"], 100., RESET + 60_000),
            grouped("Weekly · Claude", &["Claude Opus"], 90., RESET + 120_000),
            grouped("Daily · Claude", &["Claude Opus"], 100., NOW),
        ],
    );
    let row = show(&PlanBook::default(), &plan, None, None);
    assert_eq!(
        (row.status, row.left_percent, row.limits.len()),
        (Status::Low, Some(10.), 4)
    );
    assert_eq!(row.resets_at, DateTime::from_timestamp_millis(RESET + 120_000));
}

#[test]
fn session_only_logins_respect_sign_out_and_changes_to_the_login_identity() {
    let mut book = PlanBook::default();
    let mut plan = plan(SessionAgent::Claude, vec![]);
    plan.account = Some("a_1".into());
    plan.plan = Some("Claude Max".into());
    book.read(std::slice::from_ref(&plan));
    let session = PlanReport {
        agent: SessionAgent::Claude,
        account: plan.account.clone(),
        limits: vec![limit("Session", 30., Some(RESET))],
        at: NOW - 100,
        snapshot: None,
    };
    book.reported(&session);
    let absent = book.readings(&[]);
    assert_eq!(absent.len(), 1);
    assert_eq!(absent[0].plan.account, plan.account);
    assert_eq!(absent[0].limits[0].source, LimitSource::Session);

    let signed_out = PlanUsage {
        fetched_at: Some(NOW - 50),
        ..PlanUsage::signed_out(plan.agent, plan.account.clone())
    };
    book.read(&[signed_out]);
    assert!(book.readings(&[]).is_empty());

    book.reported(&PlanReport { at: NOW, ..session });
    assert_eq!(book.readings(&[]).len(), 1);
    let changed = PlanUsage {
        plan: Some("Claude Pro".into()),
        ..plan
    };
    book.read(&[changed]);
    assert!(book.readings(&[]).is_empty());
}

#[test]
fn an_undated_probe_lacking_a_session_limit_preserves_it_in_the_report() {
    let mut book = PlanBook::default();
    let plan = plan(SessionAgent::Claude, vec![limit("Session", 5., Some(RESET))]);
    book.reported(&PlanReport {
        agent: plan.agent,
        account: None,
        at: NOW - 100,
        limits: vec![limit("Weekly", 90., Some(RESET))],
        snapshot: None,
    });
    book.read(std::slice::from_ref(&plan));
    let row = show(&book, &plan, None, None);
    assert_eq!(row.status, Status::Low);
    assert!(
        row.limits
            .iter()
            .any(|limit| limit.label == "Weekly" && limit.source == LimitSource::Session)
    );
    assert_eq!(book.shown(std::slice::from_ref(&plan)), [plan]);
}

#[test]
fn a_login_kept_by_a_session_uses_its_newer_probe_after_a_partial_batch() {
    let mut book = PlanBook::default();
    let mut claude = PlanUsage {
        fetched_at: Some(NOW - 1),
        ..plan(SessionAgent::Claude, vec![limit("Weekly", 20., Some(RESET))])
    };
    claude.account = Some("a_1".into());
    book.reported(&PlanReport {
        agent: claude.agent,
        account: claude.account.clone(),
        limits: vec![limit("Weekly", 100., Some(RESET))],
        at: NOW - 5,
        snapshot: None,
    });
    book.read(std::slice::from_ref(&claude));
    let next = [plan(SessionAgent::Codex, vec![])];
    book.read(&next);
    let readings = book.readings(&next);
    let row = readings
        .iter()
        .find(|row| row.plan.agent == SessionAgent::Claude)
        .expect("session login");
    assert_eq!(row.limits[0].limit.used_percent, 20.);
    assert_eq!(row.limits[0].source, LimitSource::Probe);
}

#[cfg(feature = "grok")]
#[test]
fn grok_report_orders_by_billing_time_while_the_ui_keeps_receipt_order() {
    let mut book = PlanBook::default();
    let empty = PlanUsage::signed_out(SessionAgent::Grok, None);
    for (fetched_at, received, used) in [(NOW - 10, NOW + 5, 88.), (NOW - 20, NOW + 10, 12.)] {
        let snapshot = PlanUsage {
            fetched_at: Some(fetched_at),
            ..plan(SessionAgent::Grok, vec![limit("Weekly", used, Some(RESET))])
        };
        book.reported(&PlanReport {
            agent: SessionAgent::Grok,
            account: None,
            at: received,
            limits: snapshot.limits.clone(),
            snapshot: Some(Box::new(snapshot)),
        });
    }
    assert_eq!(show(&book, &empty, None, None).left_percent, Some(12.));
    assert_eq!(book.shown(&[empty])[0].limits[0].used_percent, 12.);
}

fn stopped(plan: &PlanUsage, book: &PlanBook, model: Option<&str>, stops: &Stops) -> AgentUsage {
    report(
        &book.readings(std::slice::from_ref(plan)),
        now(),
        ReportOptions {
            agent: Some(plan.agent),
            model,
            via: Some(Via::Subscription),
            subsessions: SubsessionAgents::default(),
            inventory: None,
            stops,
        },
    )
    .agents
    .remove(0)
}

fn refusal(plan: &PlanUsage, model: Option<&str>, window: Option<i64>) -> Stops {
    let mut stops = Stops::new();
    stops.record(
        (plan.agent, plan.account.clone()),
        super::stops::Stop {
            at: DateTime::from_timestamp_millis(NOW - 10_000),
            resets_at: window.and_then(DateTime::from_timestamp_millis),
            model: model.map(str::to_owned),
            window_label: None,
            thread: None,
            cleared: false,
        },
        now(),
    );
    stops
}

#[test]
fn refusal_matches_the_most_used_limit_in_its_window_and_never_exhausts_another_model() {
    let plan = plan(
        SessionAgent::Claude,
        vec![
            limit("Weekly", 66., Some(RESET)),
            limit("Weekly · Fable", 89., Some(RESET + 3_000)),
            limit("Weekly · Opus", 40., Some(RESET)),
        ],
    );
    let stops = refusal(&plan, Some("claude-fable-5-2"), Some(RESET));
    let book = PlanBook::default();
    let fable = stopped(&plan, &book, Some("claude-fable-5-2"), &stops);
    assert_eq!(
        (fable.status, fable.limits[0].left_percent, fable.limits[1].left_percent),
        (Status::Exhausted, 34., 0.)
    );
    let opus = stopped(&plan, &book, Some("claude-opus-5-5"), &stops);
    assert_eq!(
        (opus.status, opus.limits[0].left_percent, opus.limits[1].left_percent),
        (Status::Ok, 34., 60.)
    );
}

#[test]
fn a_refusal_matched_to_a_shared_session_window_applies_to_every_model() {
    for (agent, refused, other) in [
        (SessionAgent::Claude, "claude-fable-5-2", "claude-opus-5-5"),
        (SessionAgent::Codex, "gpt-5.4", "gpt-5.2"),
    ] {
        let plan = plan(agent, vec![limit("Session", 40., Some(RESET))]);
        let stops = refusal(&plan, Some(refused), Some(RESET));
        let book = PlanBook::default();
        for model in [None, Some(refused), Some(other)] {
            let row = stopped(&plan, &book, model, &stops);
            assert_eq!((row.status, row.limits[0].left_percent), (Status::Exhausted, 0.));
        }
    }
}

#[test]
fn an_antigravity_refusal_without_a_model_does_not_block_any_named_group() {
    let group = |label: &str, model: &str, used| Limit {
        models: vec![model.into()],
        ..limit(label, used, Some(RESET))
    };
    let plan = plan(
        SessionAgent::Antigravity,
        vec![
            group("Weekly · Gemini", "Gemini Flash", 10.),
            group("Weekly · Claude", "Claude Opus", 50.),
        ],
    );
    let stops = refusal(&plan, None, Some(RESET));
    let book = PlanBook::default();
    for (model, left) in [(None, 90.), (Some("gemini-flash"), 90.), (Some("claude-opus"), 50.)] {
        let row = stopped(&plan, &book, model, &stops);
        assert_eq!((row.status, row.left_percent), (Status::Ok, Some(left)));
    }
    let unscoped = PlanUsage { limits: vec![], ..plan };
    for model in [None, Some("gemini-flash")] {
        assert_eq!(stopped(&unscoped, &book, model, &stops).status, Status::Exhausted);
    }
}

#[test]
fn an_unmatched_stop_blocks_only_its_scope_until_newer_dated_evidence_shows_room() {
    let mut plan = plan(SessionAgent::Codex, vec![limit("Weekly", 10., Some(RESET + 200_000))]);
    let stops = refusal(&plan, Some("gpt-5.4"), None);
    let mut book = PlanBook::default();
    book.read(std::slice::from_ref(&plan));
    let blocked = stopped(&plan, &book, Some("gpt-5.4"), &stops);
    assert_eq!(
        (blocked.status, blocked.limits[0].left_percent, blocked.resets_at),
        (Status::Exhausted, 90., None)
    );
    assert_eq!(stopped(&plan, &book, Some("gpt-5.2"), &stops).status, Status::Ok);
    book.reported(&PlanReport {
        agent: plan.agent,
        account: None,
        limits: plan.limits.clone(),
        at: NOW - 1,
        snapshot: None,
    });
    assert_eq!(stopped(&plan, &book, Some("gpt-5.4"), &stops).status, Status::Ok);

    plan.fetched_at = Some(NOW - 2);
    assert_eq!(
        stopped(&plan, &PlanBook::default(), Some("gpt-5.4"), &stops).status,
        Status::Ok
    );
}

#[test]
fn a_bound_refusal_clears_when_its_specific_window_rolls_over() {
    let mut plan = plan(
        SessionAgent::Claude,
        vec![
            limit("Weekly", 90., Some(RESET)),
            limit("Weekly · Fable", 95., Some(RESET)),
        ],
    );
    let mut stop = super::stops::Stop {
        at: DateTime::from_timestamp_millis(NOW - 1),
        resets_at: DateTime::from_timestamp_millis(RESET),
        model: Some("claude-fable-5-2".into()),
        window_label: None,
        thread: None,
        cleared: false,
    };
    let book = PlanBook::default();
    stop.bind(plan.agent, &book.readings(std::slice::from_ref(&plan))[0].limits);
    let mut stops = Stops::new();
    stops.record((plan.agent, None), stop, now());
    plan.limits[1].resets_at = Some(RESET + 604_800_000);
    plan.limits[1].used_percent = 5.;

    let row = stopped(&plan, &book, Some("claude-fable-5-2"), &stops);
    assert_eq!(row.status, Status::Low);
    assert_eq!(row.limits[0].left_percent, 10.);
}

#[test]
fn antigravity_refusal_does_not_zero_another_group_with_the_same_reset() {
    let group = |label: &str, model: &str, used| Limit {
        models: vec![model.into()],
        ..limit(label, used, Some(RESET))
    };
    let plan = plan(
        SessionAgent::Antigravity,
        vec![
            group("Weekly · Gemini", "Gemini 3.8 Flash", 10.),
            group("Weekly · Claude", "Claude Opus 4.6", 50.),
        ],
    );
    let stops = refusal(&plan, Some("claude-opus-4-6-thinking"), Some(RESET));
    let book = PlanBook::default();
    let all = stopped(&plan, &book, None, &stops);
    assert_eq!((all.status, all.left_percent), (Status::Ok, Some(90.)));
    assert_eq!(
        all.limits.iter().map(|limit| limit.left_percent).collect::<Vec<_>>(),
        [90., 0.]
    );
    assert_eq!(
        stopped(&plan, &book, Some("gemini-3.8-flash"), &stops).status,
        Status::Ok
    );
}
