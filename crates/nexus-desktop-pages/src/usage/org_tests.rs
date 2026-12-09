//! Usage's Coding agents, Cloud and Artifacts tabs: the parsers over the contract's bodies, a route this
//! Gateway does not serve, who sees which tab, and the page's reads, permission gate and states.

#[path = "../budgets_test_support.rs"]
#[allow(dead_code)] // The shared fixture has fields these tests do not read.
mod support;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use gpui_kit::{AnyWindowHandle, AppContext, Entity, TestAppContext};
use nexus_client::{CoreError, Error, Transport};
use serde_json::{Value, json};
use support::backend::{BackendFixture, Pending};

use super::org::{ARTIFACTS_PERMISSION, CLOUD_PERMISSION, tab_shown};
use super::org_model::{
    Allowance, ArtifactUsage, CloudFigures, CloudUsage, NOT_MEASURED, OwnPlan, OwnPlanUsage, SessionCounts,
    SessionStats, agent_label, audience_label, count_text, duration_text, estimate_text, hours_text, rate_text,
    route_label, served,
};
use super::{Adoption, Me, Range, TABS, Tab, UsagePage};
use crate::gateway::Verb;
use crate::pages::Load;

const MEMBER: &[&str] = &["spend.read_own"];
const MANAGER: &[&str] = &["spend.read_own", "spend.read_all", "artifacts.manage_all"];

const CLOUD: &str = nexus_client::spend::CLOUD_USAGE;
const ARTIFACTS: &str = nexus_client::spend::ARTIFACT_USAGE;
const SESSIONS: &str = nexus_client::spend::AGENT_SESSIONS;
const SUBSCRIPTION: &str = nexus_client::spend::AGENT_SUBSCRIPTION;
const ADOPTION: &str = nexus_client::spend::AGENTS;
const MEMBERS: &str = nexus_client::account::MEMBERS;
const TENANT: &str = nexus_client::account::TENANT;

/* ------------------------------------------------------------------ bodies of the contract */

fn counts_row(key: Option<&str>, started: u64, succeeded: u64, failed: u64, interrupted: u64) -> Value {
    let mut row = json!({
        "started": started, "succeeded": succeeded, "failed": failed, "interrupted": interrupted, "lost": 0,
        "successRate": 0.75, "medianDurationMs": 720000, "p90DurationMs": 1500000
    });
    if let Some(key) = key {
        row["key"] = json!(key);
    }
    row
}

/// `AgentSessionStats`: 10 sessions started, 8 with an outcome, so 2 still run.
fn session_stats_by(group_by: &str, scope: &str, keys: [&str; 2]) -> Value {
    let mut claude = counts_row(Some(keys[0]), 7, 5, 1, 0);
    claude["successRate"] = json!(0.8333);
    claude["medianDurationMs"] = json!(45000);
    let mut codex = counts_row(Some(keys[1]), 3, 1, 0, 1);
    codex["successRate"] = json!(0.5);
    codex["medianDurationMs"] = json!(3900000);
    json!({
        "from": "2026-12-01", "to": "2026-12-03", "scope": scope, "approximate": true, "groupBy": group_by,
        "totals": counts_row(None, 10, 6, 1, 1),
        "groups": [claude, codex],
        "series": [
            {"day": "2026-12-01", "started": 4, "succeeded": 2, "failed": 0, "interrupted": 0, "lost": 0},
            {"day": "2026-12-02", "started": 0, "succeeded": 0, "failed": 0, "interrupted": 0, "lost": 0},
            {"day": "2026-12-03", "started": 6, "succeeded": 4, "failed": 1, "interrupted": 1, "lost": 0}
        ]
    })
}

fn session_stats() -> Value {
    session_stats_by("agent", "org", ["claude", "codex"])
}

/// Two sessions started, none ended: the rate and the median are null, not 0.
fn sessions_none_ended() -> Value {
    json!({
        "from": "2026-12-01", "to": "2026-12-03", "scope": "org", "approximate": true, "groupBy": "day",
        "totals": {"started": 2, "succeeded": 0, "failed": 0, "interrupted": 0, "lost": 0,
                   "successRate": null, "medianDurationMs": null, "p90DurationMs": null},
        "groups": [],
        "series": [{"day": "2026-12-01", "started": 2, "succeeded": 0, "failed": 0, "interrupted": 0, "lost": 0}]
    })
}

/// No session in the range at all.
fn sessions_empty() -> Value {
    let mut body = sessions_none_ended();
    body["totals"]["started"] = json!(0);
    body["series"] = json!([]);
    body
}

fn own_plan_body() -> Value {
    json!({
        "from": "2026-12-01", "to": "2026-12-03", "groupBy": "agent", "scope": "own",
        "totals": {"calls": 12, "inputTokens": 1000, "outputTokens": 500, "cacheReadTokens": 2000,
                   "cacheCreationTokens": 300, "estimatedCostUsdDecimal": "12.250000", "unpricedCalls": 0},
        "groups": [
            {"key": "claude", "label": "Claude Code", "calls": 9, "inputTokens": 800, "outputTokens": 400,
             "cacheReadTokens": 1500, "cacheCreationTokens": 200, "estimatedCostUsdDecimal": "10.000000",
             "unpricedCalls": 0},
            {"key": "codex", "label": "Codex", "calls": 3, "inputTokens": 200, "outputTokens": 100,
             "cacheReadTokens": null, "cacheCreationTokens": null, "estimatedCostUsdDecimal": null,
             "unpricedCalls": 3}
        ],
        "series": []
    })
}

/// No row at all: every figure is null.
fn own_plan_none() -> Value {
    json!({
        "from": "2026-12-01", "to": "2026-12-03", "groupBy": "agent", "scope": "org",
        "totals": {"calls": null, "inputTokens": null, "outputTokens": null, "cacheReadTokens": null,
                   "cacheCreationTokens": null, "estimatedCostUsdDecimal": null, "unpricedCalls": null},
        "groups": [],
        "series": []
    })
}

fn adoption_body() -> Value {
    json!({"scope": "org", "days": [
        {"day": "2026-12-01", "engineers": 2, "products": [{"product": "agents", "engineers": 2}],
         "people": [{"userId": "u1"}], "subscription": [{"userId": "u2"}]},
        {"day": "2026-12-02", "engineers": 1, "products": [{"product": "agents", "engineers": 1}],
         "people": [{"userId": "u1"}], "subscription": []}
    ]})
}

fn cloud_day_body() -> Value {
    json!({
        "from": "2026-12-01", "to": "2026-12-03", "groupBy": "day",
        "totals": {"sessionsStarted": 3, "machineHours": 4.5, "planHours": 2.0},
        "groups": [{"day": "2026-12-01", "sessionsStarted": 3, "machineHours": 4.5, "planHours": 2.0}],
        "series": [
            {"day": "2026-12-01", "sessionsStarted": 3, "machineHours": 4.5, "planHours": 2.0},
            {"day": "2026-12-02", "sessionsStarted": 0, "machineHours": 0, "planHours": 0},
            {"day": "2026-12-03", "sessionsStarted": 0, "machineHours": 0, "planHours": 0}
        ],
        "allowance": null
    })
}

fn allowance_body() -> Value {
    json!({"resetAt": "2027-01-01T00:00:00Z", "includedHours": 20.0, "usedHours": 7.5, "leftHours": 12.5})
}

fn cloud_person_body() -> Value {
    json!({
        "from": "2026-12-01", "to": "2026-12-03", "groupBy": "person",
        "totals": {"sessionsStarted": 3, "machineHours": 4.5, "planHours": 2.0},
        "groups": [
            {"userId": "u1", "sessionsStarted": 2, "machineHours": 3.0, "planHours": 2.0},
            {"userId": "u9", "sessionsStarted": 1, "machineHours": 1.5, "planHours": 0.0}
        ],
        "series": [{"day": "2026-12-01", "sessionsStarted": 3, "machineHours": 4.5, "planHours": 2.0}],
        "allowance": allowance_body()
    })
}

/// A range with no cloud usage: every figure is a real zero, and the plan has no cloud hours.
fn cloud_zero_body() -> Value {
    json!({
        "from": "2026-12-01", "to": "2026-12-09", "groupBy": "day",
        "totals": {"sessionsStarted": 0, "machineHours": 0.0, "planHours": 0.0},
        "groups": [],
        "series": [{"day": "2026-12-01", "sessionsStarted": 0, "machineHours": 0.0, "planHours": 0.0}],
        "allowance": null
    })
}

fn artifacts_body() -> Value {
    json!({
        "from": "2026-12-01", "to": "2026-12-03",
        "published": {"pages": 4, "chats": 2, "sessions": 1},
        "byAudience": [
            {"audience": "org", "count": 3}, {"audience": "teams", "count": 1}, {"audience": "people", "count": 0},
            {"audience": "external", "count": 2}, {"audience": "public", "count": 1}
        ],
        "topAuthors": [{"userId": "u1", "count": 5}, {"userId": "u2", "count": 2}],
        "series": [
            {"day": "2026-12-01", "published": 2}, {"day": "2026-12-02", "published": 0},
            {"day": "2026-12-03", "published": 5}
        ],
        "external": {"opens": 9, "readers": 3, "requests": 1, "reports": 0}
    })
}

/// Nothing shared in the range.
fn artifacts_zero_body() -> Value {
    json!({
        "from": "2026-12-01", "to": "2026-12-09",
        "published": {"pages": 0, "chats": 0, "sessions": 0},
        "byAudience": [
            {"audience": "org", "count": 0}, {"audience": "teams", "count": 0}, {"audience": "people", "count": 0},
            {"audience": "external", "count": 0}, {"audience": "public", "count": 0}
        ],
        "topAuthors": [],
        "series": [{"day": "2026-12-01", "published": 0}],
        "external": {"opens": 0, "readers": 0, "requests": 0, "reports": 0}
    })
}

fn me_body(permissions: &[&str]) -> Value {
    json!({"tenant": {"kind": "company"}, "permissions": permissions})
}

fn me(permissions: &[&str]) -> Me {
    Me::parse(&me_body(permissions)).unwrap()
}

fn gateway_error(status: u16, code: Option<&str>) -> Error {
    CoreError {
        status,
        message: "boom".into(),
        code: code.map(String::from),
        interval: None,
        details: None,
    }
    .into()
}

/* ------------------------------------------------------------------ parsing */

#[test]
fn reads_the_session_stats_of_the_contract() {
    let stats = SessionStats::parse(&session_stats()).unwrap();
    assert!(!stats.member);
    assert_eq!(
        stats.totals,
        SessionCounts {
            started: 10,
            succeeded: 6,
            failed: 1,
            interrupted: 1,
            lost: 0,
            success_rate: Some(0.75),
            median_ms: Some(720_000),
        }
    );
    let keys: Vec<&str> = stats.groups.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(keys, ["claude", "codex"]);
    assert_eq!(stats.groups[0].1.started, 7);
    assert_eq!(stats.groups[1].1.median_ms, Some(3_900_000));
    assert_eq!(
        stats.series,
        vec![
            ("2026-12-01".to_string(), 4),
            ("2026-12-02".to_string(), 0),
            ("2026-12-03".to_string(), 6)
        ]
    );
}

#[test]
fn sessions_that_started_and_have_no_outcome_are_running() {
    let stats = SessionStats::parse(&session_stats()).unwrap();
    assert_eq!(stats.totals.running(), 2);
    assert_eq!(stats.groups[0].1.running(), 1);
    assert_eq!(stats.groups[1].1.running(), 1);
    // Never below zero, even for a body whose outcomes outnumber its starts.
    let odd = SessionCounts {
        started: 1,
        succeeded: 2,
        ..Default::default()
    };
    assert_eq!(odd.running(), 0);
}

#[test]
fn a_members_session_stats_say_so() {
    let member = SessionStats::parse(&session_stats_by("day", "member", ["2026-12-01", "2026-12-03"])).unwrap();
    assert!(member.member);
    assert_eq!(member.groups[0].0, "2026-12-01");
}

#[test]
fn sessions_with_no_ended_session_read_not_measured_for_the_rate_and_the_median() {
    let stats = SessionStats::parse(&sessions_none_ended()).unwrap();
    assert_eq!(stats.totals.success_rate, None);
    assert_eq!(stats.totals.median_ms, None);
    assert_eq!(NOT_MEASURED, "Not measured");
    assert_eq!(rate_text(stats.totals.success_rate), "Not measured");
    assert_eq!(duration_text(stats.totals.median_ms), "Not measured");
    assert_eq!(stats.totals.running(), 2);
}

#[test]
fn a_real_zero_is_a_figure_and_a_null_is_not_measured() {
    assert_eq!(rate_text(Some(0.)), "0%");
    assert_eq!(rate_text(Some(1.)), "100%");
    assert_eq!(rate_text(Some(0.75)), "75%");
    assert_eq!(rate_text(Some(0.8333)), "83%");
    assert_eq!(count_text(Some(0)), "0");
    assert_eq!(count_text(Some(1_234_567)), "1,234,567");
    assert_eq!(count_text(None), "Not measured");
    assert_eq!(estimate_text(Some("0.000000")), "~$0.00");
    assert_eq!(estimate_text(None), "Not measured");
    assert_eq!(duration_text(Some(0)), "~0 s");
}

#[test]
fn durations_read_in_seconds_minutes_or_hours() {
    assert_eq!(duration_text(Some(45_000)), "~45 s");
    assert_eq!(duration_text(Some(720_000)), "~12 min");
    assert_eq!(duration_text(Some(3_900_000)), "~1 h 5 min");
}

#[test]
fn own_plan_input_tokens_include_the_cache_tokens() {
    let usage = OwnPlanUsage::parse(&own_plan_body()).unwrap();
    assert!(usage.own);
    assert_eq!(usage.totals.calls, Some(12));
    // 1000 input + 2000 cache reads + 300 cache writes.
    assert_eq!(usage.totals.input_tokens, Some(3_300));
    assert_eq!(usage.totals.output_tokens, Some(500));
    assert_eq!(usage.totals.estimate.as_deref(), Some("12.250000"));
    assert_eq!(estimate_text(usage.totals.estimate.as_deref()), "~$12.25");
    assert_eq!(usage.groups.len(), 2);
    assert_eq!(usage.groups[0].0, "claude");
    assert_eq!(usage.groups[0].1.input_tokens, Some(2_500));
}

#[test]
fn own_plan_cache_tokens_the_gateway_did_not_report_count_as_none_added() {
    let usage = OwnPlanUsage::parse(&own_plan_body()).unwrap();
    let codex = &usage.groups[1].1;
    assert_eq!(codex.calls, Some(3));
    assert_eq!(codex.input_tokens, Some(200));
    // Three calls with no list price: the estimate is not measured, not $0.
    assert_eq!(codex.estimate, None);
    assert_eq!(estimate_text(codex.estimate.as_deref()), "Not measured");
}

#[test]
fn own_plan_with_null_totals_reads_not_measured() {
    let usage = OwnPlanUsage::parse(&own_plan_none()).unwrap();
    assert!(!usage.own);
    assert_eq!(usage.totals, OwnPlan::default());
    assert!(usage.groups.is_empty());
    assert_eq!(count_text(usage.totals.calls), "Not measured");
    assert_eq!(count_text(usage.totals.input_tokens), "Not measured");
    assert_eq!(estimate_text(usage.totals.estimate.as_deref()), "Not measured");
}

#[test]
fn cloud_without_an_allowance_reads_none() {
    let usage = CloudUsage::parse(&cloud_day_body()).unwrap();
    let figures = CloudFigures {
        sessions: 3,
        machine_hours: 4.5,
        plan_hours: 2.0,
    };
    assert_eq!(usage.totals, figures);
    assert_eq!(usage.groups, vec![("2026-12-01".to_string(), figures)]);
    // A day with no usage has the integer 0 in the series.
    assert_eq!(
        usage.series,
        vec![
            ("2026-12-01".to_string(), 4.5),
            ("2026-12-02".to_string(), 0.),
            ("2026-12-03".to_string(), 0.)
        ]
    );
    assert_eq!(usage.allowance, None);
}

#[test]
fn cloud_with_an_allowance_reads_its_reset_as_a_day() {
    let mut body = cloud_day_body();
    body["allowance"] = allowance_body();
    let usage = CloudUsage::parse(&body).unwrap();
    assert_eq!(
        usage.allowance,
        Some(Allowance {
            included: 20.,
            used: 7.5,
            left: 12.5,
            resets: "2027-01-01".into(),
        })
    );
    assert_eq!(hours_text(7.5), "7.5 h");
    assert_eq!(hours_text(20.), "20.0 h");
}

#[test]
fn cloud_by_person_keys_each_group_by_the_user_id() {
    let usage = CloudUsage::parse(&cloud_person_body()).unwrap();
    let keys: Vec<&str> = usage.groups.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(keys, ["u1", "u9"]);
    assert_eq!(usage.groups[1].1.machine_hours, 1.5);
    assert_eq!(usage.groups[1].1.plan_hours, 0.);
    assert!(usage.allowance.is_some());
}

#[test]
fn reads_the_artifact_usage_of_the_contract() {
    let usage = ArtifactUsage::parse(&artifacts_body()).unwrap();
    assert_eq!((usage.pages, usage.chats, usage.sessions), (4, 2, 1));
    assert_eq!(usage.published(), 7);
    assert_eq!(usage.by_audience.len(), 5);
    assert_eq!(usage.by_audience[0], ("org".to_string(), 3));
    assert_eq!(usage.by_audience[3], ("external".to_string(), 2));
    assert_eq!(usage.top_authors, vec![("u1".to_string(), 5), ("u2".to_string(), 2)]);
    assert_eq!(usage.series.len(), 3);
    assert_eq!(usage.series[2], ("2026-12-03".to_string(), 5));
    assert_eq!(
        (usage.opens, usage.readers, usage.requests, usage.reports),
        (9, 3, 1, 0)
    );
}

#[test]
fn an_artifact_range_with_nothing_shared_reads_zero_not_none() {
    let usage = ArtifactUsage::parse(&artifacts_zero_body()).unwrap();
    assert_eq!(usage.published(), 0);
    assert_eq!(usage.opens, 0);
    assert!(usage.top_authors.is_empty());
}

#[test]
fn a_body_missing_its_totals_does_not_parse() {
    let mut stats = session_stats();
    stats.as_object_mut().unwrap().remove("totals");
    assert!(SessionStats::parse(&stats).is_none());

    let mut plan = own_plan_body();
    plan.as_object_mut().unwrap().remove("totals");
    assert!(OwnPlanUsage::parse(&plan).is_none());

    let mut cloud = cloud_day_body();
    cloud.as_object_mut().unwrap().remove("totals");
    assert!(CloudUsage::parse(&cloud).is_none());

    let mut published = artifacts_body();
    published.as_object_mut().unwrap().remove("published");
    assert!(ArtifactUsage::parse(&published).is_none());
    let mut external = artifacts_body();
    external.as_object_mut().unwrap().remove("external");
    assert!(ArtifactUsage::parse(&external).is_none());
}

#[test]
fn a_body_missing_its_lists_or_of_another_shape_does_not_parse() {
    let mut stats = session_stats();
    stats.as_object_mut().unwrap().remove("groups");
    assert!(SessionStats::parse(&stats).is_none());
    let mut cloud = cloud_day_body();
    cloud.as_object_mut().unwrap().remove("series");
    assert!(CloudUsage::parse(&cloud).is_none());
    for body in [json!(null), json!([]), json!("text"), json!({})] {
        assert!(SessionStats::parse(&body).is_none(), "{body}");
        assert!(OwnPlanUsage::parse(&body).is_none(), "{body}");
        assert!(CloudUsage::parse(&body).is_none(), "{body}");
        assert!(ArtifactUsage::parse(&body).is_none(), "{body}");
    }
}

#[test]
fn names_agents_routes_and_audiences_as_people_say_them() {
    assert_eq!(agent_label("claude"), "Claude Code");
    assert_eq!(agent_label("codex"), "Codex");
    assert_eq!(agent_label("not-an-agent"), "not-an-agent");
    assert_eq!(agent_label(""), "Unknown");
    assert_eq!(route_label("nexus"), "Through Nexus Gateway");
    assert_eq!(route_label("subscription"), "Own plan");
    assert_eq!(route_label("ori"), "Ori");
    assert_eq!(route_label(""), "Unknown");
    assert_eq!(route_label("other"), "other");
    assert_eq!(audience_label("org"), "The organization");
    assert_eq!(audience_label("public"), "Public link");
    assert_eq!(audience_label("later"), "later");
}

#[test]
fn adoption_counts_each_person_once_across_gateway_and_own_plan() {
    assert_eq!(Adoption::parse(&adoption_body()).unwrap().people, 2);
    assert_eq!(Adoption::parse(&json!({"days": []})).unwrap().people, 0);
}

/* ------------------------------------------------------------------ routes this Gateway does not serve */

fn cloud_read(answer: nexus_client::Result<Value>) -> Load<Option<CloudUsage>> {
    served(answer, CloudUsage::parse)
}

fn failure<T>(load: &Load<Option<T>>) -> Option<String> {
    match load {
        Load::Failed(message) => Some(message.to_string()),
        _ => None,
    }
}

#[test]
fn a_body_the_parser_reads_is_ready() {
    match cloud_read(Ok(cloud_day_body())) {
        Load::Ready(Some(usage)) => assert_eq!(usage.totals.sessions, 3),
        other => panic!("expected a ready read, got {other:?}"),
    }
}

#[test]
fn a_404_is_a_route_this_gateway_does_not_serve() {
    assert!(matches!(cloud_read(Err(gateway_error(404, None))), Load::Ready(None)));
    assert!(matches!(
        cloud_read(Err(gateway_error(404, Some("not_found")))),
        Load::Ready(None)
    ));
}

#[test]
fn a_405_with_method_not_allowed_is_a_route_this_gateway_does_not_serve() {
    let old_release = gateway_error(405, Some("method_not_allowed"));
    assert!(matches!(cloud_read(Err(old_release)), Load::Ready(None)));
}

#[test]
fn a_405_with_another_code_and_a_500_fail_the_read() {
    let other_code = cloud_read(Err(gateway_error(405, Some("read_only"))));
    assert_eq!(failure(&other_code).as_deref(), Some("boom"));
    let no_code = cloud_read(Err(gateway_error(405, None)));
    assert_eq!(failure(&no_code).as_deref(), Some("boom"));
    let server = cloud_read(Err(gateway_error(500, None)));
    assert_eq!(failure(&server).as_deref(), Some("boom"));
    // The code is only for a 405.
    let wrong_status = cloud_read(Err(gateway_error(500, Some("method_not_allowed"))));
    assert_eq!(failure(&wrong_status).as_deref(), Some("boom"));
}

#[test]
fn a_refusal_a_bad_gateway_and_a_transport_failure_fail_the_read() {
    for status in [400, 401, 403, 429, 502, 503] {
        let read = cloud_read(Err(gateway_error(status, None)));
        assert!(failure(&read).is_some(), "{status}");
    }
    let timeout = cloud_read(Err(Error::Transport(Transport::Timeout)));
    assert_eq!(
        failure(&timeout).as_deref(),
        Some("Nexus Gateway did not answer in time")
    );
    let unreachable = cloud_read(Err(Error::Transport(Transport::Unreachable("refused".into()))));
    assert!(failure(&unreachable).is_some_and(|message| message.contains("refused")));
}

#[test]
fn a_body_in_another_shape_fails_the_read() {
    assert!(failure(&cloud_read(Ok(json!({"unexpected": true})))).is_some());
}

/* ------------------------------------------------------------------ who sees which tab */

fn shown(tab: Tab, permissions: &[&str]) -> bool {
    let me = me(permissions);
    tab_shown(tab, |permission| me.can(permission))
}

#[test]
fn a_member_sees_coding_agents_but_not_cloud_or_artifacts() {
    for (tab, _) in TABS {
        let hidden = matches!(tab, Tab::Cloud | Tab::Artifacts);
        assert_eq!(shown(tab, MEMBER), !hidden, "{tab:?}");
    }
    assert!(shown(Tab::CodingAgents, MEMBER));
    assert!(shown(Tab::CodingAgents, &[]));
}

#[test]
fn an_owner_or_admin_sees_every_tab() {
    for (tab, _) in TABS {
        assert!(shown(tab, MANAGER), "{tab:?}");
    }
}

#[test]
fn each_gated_tab_follows_its_own_permission() {
    assert_eq!(CLOUD_PERMISSION, "spend.read_all");
    assert_eq!(ARTIFACTS_PERMISSION, "artifacts.manage_all");
    assert!(shown(Tab::Cloud, &["spend.read_all"]));
    assert!(!shown(Tab::Artifacts, &["spend.read_all"]));
    assert!(shown(Tab::Artifacts, &["artifacts.manage_all"]));
    assert!(!shown(Tab::Cloud, &["artifacts.manage_all"]));
    // The permission to read one's own spend does not open the organization's cloud usage.
    assert!(!shown(Tab::Cloud, &["spend.read_own"]));
}

/* ------------------------------------------------------------------ the page */

fn fixture(cx: &mut TestAppContext) -> (Entity<UsagePage>, Arc<BackendFixture>, AnyWindowHandle) {
    support::init(cx);
    let gateway = BackendFixture::new();
    let mut page = None;
    let window = cx.add_window(|window, cx| {
        let entity = cx.new(|cx| UsagePage::new(support::ctx(window, gateway.clone()), window, cx));
        page = Some(entity.clone());
        support::Host(entity.into())
    });
    cx.run_until_parked();
    (page.unwrap(), gateway, window.into())
}

fn draw(cx: &mut TestAppContext, window: AnyWindowHandle) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
    }
    cx.run_until_parked();
}

/// Answer a pending request with `result` (a body or an error) and run what that wakes.
fn settle(pending: Pending, result: nexus_client::Result<Value>, cx: &mut TestAppContext) {
    let consumed = pending.consumed.clone();
    pending.answer.send(result).unwrap();
    cx.run_until_parked();
    assert!(consumed.load(Ordering::SeqCst), "the exact pending response must run");
}

/// The first pending request whose path `wanted` accepts. Every read of these tabs is a GET with no body.
fn take_where(gateway: &BackendFixture, what: &str, wanted: impl Fn(&str) -> bool) -> Pending {
    let mut pending = gateway.pending.lock().unwrap();
    let index = pending
        .iter()
        .position(|request| wanted(request.path.as_str()))
        .unwrap_or_else(|| {
            let paths: Vec<&str> = pending.iter().map(|request| request.path.as_str()).collect();
            panic!("No pending request for {what}; pending: {paths:?}")
        });
    let request = pending.remove(index);
    assert!(matches!(request.verb, Verb::Get), "{what} is a GET");
    assert!(request.body.is_none(), "{what} has no body");
    request
}

/// The path of the first pending request that `wanted` accepts, left pending. An unanswered request that is dropped
/// would wake its reader with an error, so a test that only looks at a request peeks at it.
fn peek(gateway: &BackendFixture, what: &str, wanted: impl Fn(&str) -> bool) -> String {
    let pending = gateway.pending.lock().unwrap();
    let request = pending
        .iter()
        .find(|request| wanted(request.path.as_str()))
        .unwrap_or_else(|| panic!("No pending request for {what}"));
    assert!(matches!(request.verb, Verb::Get), "{what} is a GET");
    assert!(request.body.is_none(), "{what} has no body");
    request.path.clone()
}

/// Every pending request for exactly `path`.
fn take_all(gateway: &BackendFixture, path: &str) -> Vec<Pending> {
    let mut pending = gateway.pending.lock().unwrap();
    let (taken, kept): (Vec<Pending>, Vec<Pending>) = std::mem::take(&mut *pending)
        .into_iter()
        .partition(|request| request.path == path);
    *pending = kept;
    taken
}

fn paths(gateway: &BackendFixture) -> Vec<String> {
    gateway
        .pending
        .lock()
        .unwrap()
        .iter()
        .map(|request| request.path.clone())
        .collect()
}

/// A path that starts with `prefix` and has `part` in its query.
fn is(prefix: &'static str, part: &'static str) -> impl Fn(&str) -> bool {
    // The route itself, then its query: `/v1/analytics/agents?` is not `/v1/analytics/agents/sessions?`.
    move |path: &str| path.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('?')) && path.contains(part)
}

/// The page, with the account read answered for `permissions`. The page and Billing's limit card each read it.
fn signed_in(
    cx: &mut TestAppContext,
    permissions: &[&str],
) -> (Entity<UsagePage>, Arc<BackendFixture>, AnyWindowHandle) {
    let (page, gateway, window) = fixture(cx);
    let reads = take_all(&gateway, TENANT);
    assert!(!reads.is_empty(), "the page reads the account");
    for read in reads {
        settle(read, Ok(me_body(permissions)), cx);
    }
    page.read_with(cx, |p, _| {
        assert!(matches!(p.me, Load::Ready(_)), "the account read must land")
    });
    (page, gateway, window)
}

/* ------------------------------------------------------------------ the page: the permission gate */

#[gpui_kit::test]
fn a_member_never_reads_cloud_or_artifacts_and_sees_neither_tab(cx: &mut TestAppContext) {
    let (page, gateway, window) = signed_in(cx, MEMBER);
    page.read_with(cx, |p, _| {
        assert!(!p.can(CLOUD_PERMISSION));
        assert!(!p.can(ARTIFACTS_PERMISSION));
        assert!(!tab_shown(Tab::Cloud, |permission| p.can(permission)));
        assert!(!tab_shown(Tab::Artifacts, |permission| p.can(permission)));
        assert!(tab_shown(Tab::CodingAgents, |permission| p.can(permission)));
    });
    for tab in [Tab::Cloud, Tab::Artifacts] {
        page.update(cx, |p, cx| p.set_tab(tab, cx));
        draw(cx, window);
        assert_eq!(page.read_with(cx, |p, _| p.tab), tab);
    }
    for path in paths(&gateway) {
        assert!(
            !path.starts_with(CLOUD) && !path.starts_with(ARTIFACTS),
            "a member's page asked for {path}"
        );
        assert_ne!(path, MEMBERS, "a member's page read the member list");
    }
    page.read_with(cx, |p, _| {
        assert!(matches!(p.org.cloud, Load::Loading));
        assert!(matches!(p.org.cloud_people, Load::Loading));
        assert!(matches!(p.org.artifacts, Load::Loading));
    });
}

#[gpui_kit::test]
fn a_member_reads_coding_agents_and_the_gate_is_not_a_blanket_block(cx: &mut TestAppContext) {
    let (page, gateway, window) = signed_in(cx, MEMBER);
    page.update(cx, |p, cx| p.set_tab(Tab::CodingAgents, cx));
    for group in ["groupBy=day", "groupBy=agent", "groupBy=via"] {
        let path = peek(&gateway, group, is(SESSIONS, group));
        assert!(path.contains("from=") && path.contains("to="), "{path}");
    }
    peek(&gateway, "own plan", is(SUBSCRIPTION, "groupBy=agent"));
    draw(cx, window);
}

#[gpui_kit::test]
fn an_owner_reads_cloud_by_day_and_by_person_and_the_artifacts_of_the_range(cx: &mut TestAppContext) {
    let (page, gateway, window) = signed_in(cx, MANAGER);
    page.read_with(cx, |p, _| {
        assert!(tab_shown(Tab::Cloud, |permission| p.can(permission)));
        assert!(tab_shown(Tab::Artifacts, |permission| p.can(permission)));
    });

    page.update(cx, |p, cx| p.set_tab(Tab::Cloud, cx));
    for group in ["groupBy=day", "groupBy=person"] {
        let path = peek(&gateway, group, is(CLOUD, group));
        assert!(path.contains("from=") && path.contains("to="), "{path}");
    }
    peek(&gateway, "the member list", |path| path == MEMBERS);
    draw(cx, window);

    page.update(cx, |p, cx| p.set_tab(Tab::Artifacts, cx));
    let path = peek(&gateway, "artifacts", |path| path.starts_with(ARTIFACTS));
    assert!(path.contains("from=") && path.contains("to="), "{path}");
    assert!(!path.contains("groupBy"), "{path}");
    draw(cx, window);
}

/* ------------------------------------------------------------------ the page: Cloud */

/// An owner on Cloud, the by-day read answered with `result`. The window is drawn while it loads and after.
fn cloud_after(result: nexus_client::Result<Value>, cx: &mut TestAppContext) -> Entity<UsagePage> {
    let (page, gateway, window) = signed_in(cx, MANAGER);
    page.update(cx, |p, cx| p.set_tab(Tab::Cloud, cx));
    draw(cx, window);
    settle(
        take_where(&gateway, "cloud by day", is(CLOUD, "groupBy=day")),
        result,
        cx,
    );
    draw(cx, window);
    page
}

#[gpui_kit::test]
fn a_cloud_range_with_no_usage_reads_zero_sessions_and_draws(cx: &mut TestAppContext) {
    let page = cloud_after(Ok(cloud_zero_body()), cx);
    page.read_with(cx, |p, _| match &p.org.cloud {
        Load::Ready(Some(usage)) => {
            assert_eq!(usage.totals.sessions, 0);
            assert_eq!(usage.totals.machine_hours, 0.);
            assert!(usage.allowance.is_none());
        }
        other => panic!("expected an empty cloud read, got {other:?}"),
    });
}

#[gpui_kit::test]
fn a_cloud_server_error_fails_the_read_with_the_gateways_message_and_draws(cx: &mut TestAppContext) {
    let page = cloud_after(Err(gateway_error(500, None)), cx);
    page.read_with(cx, |p, _| {
        assert_eq!(failure(&p.org.cloud).as_deref(), Some("boom"));
    });
}

#[gpui_kit::test]
fn a_cloud_route_the_gateway_does_not_serve_reads_not_measured_and_draws(cx: &mut TestAppContext) {
    let page = cloud_after(Err(gateway_error(404, None)), cx);
    page.read_with(cx, |p, _| assert!(matches!(p.org.cloud, Load::Ready(None))));
}

#[gpui_kit::test]
fn a_cloud_route_an_old_release_answers_with_405_reads_not_measured_and_draws(cx: &mut TestAppContext) {
    let page = cloud_after(Err(gateway_error(405, Some("method_not_allowed"))), cx);
    page.read_with(cx, |p, _| assert!(matches!(p.org.cloud, Load::Ready(None))));
}

#[gpui_kit::test]
fn a_cloud_body_in_another_shape_fails_the_read_and_draws(cx: &mut TestAppContext) {
    let page = cloud_after(Ok(json!({"totals": {}})), cx);
    page.read_with(cx, |p, _| assert!(failure(&p.org.cloud).is_some()));
}

/// An owner on Cloud with usage, the member list answered, and the by-person read answered with `people`.
fn cloud_with_people(people: nexus_client::Result<Value>, cx: &mut TestAppContext) -> Entity<UsagePage> {
    let (page, gateway, window) = signed_in(cx, MANAGER);
    page.update(cx, |p, cx| p.set_tab(Tab::Cloud, cx));
    let members = json!({"members": [
        {"userId": "u1", "name": "Ada"}, {"userId": "u2", "email": "bo@example.test"}
    ]});
    settle(
        take_where(&gateway, "the member list", |path| path == MEMBERS),
        Ok(members),
        cx,
    );
    let mut day = cloud_day_body();
    day["allowance"] = allowance_body();
    settle(
        take_where(&gateway, "cloud by day", is(CLOUD, "groupBy=day")),
        Ok(day),
        cx,
    );
    settle(
        take_where(&gateway, "cloud by person", is(CLOUD, "groupBy=person")),
        people,
        cx,
    );
    draw(cx, window);
    page
}

#[gpui_kit::test]
fn cloud_with_usage_draws_its_allowance_and_a_row_per_person(cx: &mut TestAppContext) {
    let page = cloud_with_people(Ok(cloud_person_body()), cx);
    page.read_with(cx, |p, _| {
        assert_eq!(p.names.get("u1").map(String::as_str), Some("Ada"));
        assert_eq!(p.names.get("u2").map(String::as_str), Some("bo@example.test"));
        match (&p.org.cloud, &p.org.cloud_people) {
            (Load::Ready(Some(day)), Load::Ready(Some(people))) => {
                assert_eq!(day.allowance.as_ref().map(|a| a.resets.as_str()), Some("2027-01-01"));
                assert_eq!(people.groups.len(), 2);
            }
            other => panic!("expected both cloud reads, got {other:?}"),
        }
    });
}

#[gpui_kit::test]
fn cloud_people_that_the_gateway_cannot_serve_read_not_measured_and_draw(cx: &mut TestAppContext) {
    let page = cloud_with_people(Err(gateway_error(405, Some("method_not_allowed"))), cx);
    page.read_with(cx, |p, _| {
        assert!(matches!(p.org.cloud, Load::Ready(Some(_))));
        assert!(matches!(p.org.cloud_people, Load::Ready(None)));
    });
}

#[gpui_kit::test]
fn cloud_people_that_fail_to_read_fail_their_table_alone_and_draw(cx: &mut TestAppContext) {
    let page = cloud_with_people(Err(gateway_error(500, None)), cx);
    page.read_with(cx, |p, _| {
        assert!(matches!(p.org.cloud, Load::Ready(Some(_))));
        assert_eq!(failure(&p.org.cloud_people).as_deref(), Some("boom"));
    });
}

/* ------------------------------------------------------------------ the page: Artifacts */

/// An owner on Artifacts, the read answered with `result`. The window is drawn while it loads and after.
fn artifacts_after(result: nexus_client::Result<Value>, cx: &mut TestAppContext) -> Entity<UsagePage> {
    let (page, gateway, window) = signed_in(cx, MANAGER);
    page.update(cx, |p, cx| p.set_tab(Tab::Artifacts, cx));
    draw(cx, window);
    settle(
        take_where(&gateway, "artifacts", |path| path.starts_with(ARTIFACTS)),
        result,
        cx,
    );
    draw(cx, window);
    page
}

#[gpui_kit::test]
fn an_artifacts_range_with_nothing_shared_reads_zero_and_draws(cx: &mut TestAppContext) {
    let page = artifacts_after(Ok(artifacts_zero_body()), cx);
    page.read_with(cx, |p, _| match &p.org.artifacts {
        Load::Ready(Some(usage)) => {
            assert_eq!(usage.published(), 0);
            assert_eq!(usage.opens, 0);
        }
        other => panic!("expected an empty artifacts read, got {other:?}"),
    });
}

#[gpui_kit::test]
fn artifacts_with_shares_draw_their_audiences_and_authors(cx: &mut TestAppContext) {
    let page = artifacts_after(Ok(artifacts_body()), cx);
    page.read_with(cx, |p, _| {
        assert!(matches!(&p.org.artifacts, Load::Ready(Some(usage)) if usage.published() == 7));
    });
}

#[gpui_kit::test]
fn an_artifacts_server_error_fails_the_read_and_draws(cx: &mut TestAppContext) {
    let page = artifacts_after(Err(gateway_error(500, None)), cx);
    page.read_with(cx, |p, _| {
        assert_eq!(failure(&p.org.artifacts).as_deref(), Some("boom"));
    });
}

#[gpui_kit::test]
fn an_artifacts_route_the_gateway_does_not_serve_reads_not_measured_and_draws(cx: &mut TestAppContext) {
    let page = artifacts_after(Err(gateway_error(404, None)), cx);
    page.read_with(cx, |p, _| assert!(matches!(p.org.artifacts, Load::Ready(None))));
}

#[gpui_kit::test]
fn an_artifacts_route_an_old_release_answers_with_405_reads_not_measured_and_draws(cx: &mut TestAppContext) {
    let page = artifacts_after(Err(gateway_error(405, Some("method_not_allowed"))), cx);
    page.read_with(cx, |p, _| assert!(matches!(p.org.artifacts, Load::Ready(None))));
}

/* ------------------------------------------------------------------ the page: Coding agents */

/// The page on Coding agents for `permissions`, drawn once while its five reads are pending.
fn coding_agents(
    cx: &mut TestAppContext,
    permissions: &[&str],
) -> (Entity<UsagePage>, Arc<BackendFixture>, AnyWindowHandle) {
    let (page, gateway, window) = signed_in(cx, permissions);
    page.update(cx, |p, cx| p.set_tab(Tab::CodingAgents, cx));
    draw(cx, window);
    (page, gateway, window)
}

fn sessions_by_day(gateway: &BackendFixture) -> Pending {
    take_where(gateway, "sessions by day", is(SESSIONS, "groupBy=day"))
}

fn sessions_by_agent(gateway: &BackendFixture) -> Pending {
    take_where(gateway, "sessions by agent", is(SESSIONS, "groupBy=agent"))
}

fn sessions_by_route(gateway: &BackendFixture) -> Pending {
    take_where(gateway, "sessions by route", is(SESSIONS, "groupBy=via"))
}

fn own_plan(gateway: &BackendFixture) -> Pending {
    take_where(gateway, "own plan", is(SUBSCRIPTION, "groupBy=agent"))
}

fn adoption(gateway: &BackendFixture) -> Pending {
    take_where(gateway, "adoption", is(ADOPTION, ""))
}

#[gpui_kit::test]
fn coding_agents_draw_sessions_routes_the_own_plan_and_active_engineers(cx: &mut TestAppContext) {
    let (page, gateway, window) = coding_agents(cx, MANAGER);
    settle(
        sessions_by_day(&gateway),
        Ok(session_stats_by("day", "org", ["2026-12-01", "2026-12-03"])),
        cx,
    );
    settle(sessions_by_agent(&gateway), Ok(session_stats()), cx);
    settle(
        sessions_by_route(&gateway),
        Ok(session_stats_by("via", "org", ["nexus", "subscription"])),
        cx,
    );
    settle(own_plan(&gateway), Ok(own_plan_body()), cx);
    settle(adoption(&gateway), Ok(adoption_body()), cx);
    draw(cx, window);
    page.read_with(cx, |p, _| {
        assert!(matches!(&p.org.sessions, Load::Ready(Some(s)) if !s.member && s.totals.started == 10));
        assert!(matches!(&p.org.by_agent, Load::Ready(Some(s)) if s.groups.len() == 2));
        assert!(matches!(&p.org.by_route, Load::Ready(Some(s)) if s.groups.len() == 2));
        assert!(matches!(&p.org.own_plan, Load::Ready(Some(u)) if u.groups.len() == 2));
        assert!(matches!(&p.adoption, Load::Ready(a) if a.people == 2));
    });
}

#[gpui_kit::test]
fn a_member_sees_their_own_sessions_and_own_plan_figures(cx: &mut TestAppContext) {
    let (page, gateway, window) = coding_agents(cx, MEMBER);
    settle(
        sessions_by_day(&gateway),
        Ok(session_stats_by("day", "member", ["2026-12-01", "2026-12-03"])),
        cx,
    );
    settle(
        sessions_by_agent(&gateway),
        Ok(session_stats_by("agent", "member", ["claude", "codex"])),
        cx,
    );
    settle(
        sessions_by_route(&gateway),
        Ok(session_stats_by("via", "member", ["nexus", "subscription"])),
        cx,
    );
    settle(own_plan(&gateway), Ok(own_plan_body()), cx);
    draw(cx, window);
    page.read_with(cx, |p, _| {
        assert!(matches!(&p.org.sessions, Load::Ready(Some(s)) if s.member));
        assert!(matches!(&p.org.own_plan, Load::Ready(Some(u)) if u.own));
    });
}

#[gpui_kit::test]
fn coding_agents_on_a_gateway_without_the_routes_read_not_measured(cx: &mut TestAppContext) {
    let (page, gateway, window) = coding_agents(cx, MANAGER);
    settle(sessions_by_day(&gateway), Err(gateway_error(404, None)), cx);
    settle(sessions_by_agent(&gateway), Err(gateway_error(404, None)), cx);
    settle(
        sessions_by_route(&gateway),
        Err(gateway_error(405, Some("method_not_allowed"))),
        cx,
    );
    settle(own_plan(&gateway), Err(gateway_error(404, None)), cx);
    draw(cx, window);
    page.read_with(cx, |p, _| {
        assert!(matches!(p.org.sessions, Load::Ready(None)));
        assert!(matches!(p.org.by_agent, Load::Ready(None)));
        assert!(matches!(p.org.by_route, Load::Ready(None)));
        assert!(matches!(p.org.own_plan, Load::Ready(None)));
        // Active engineers keep the Adoption tab's read, still pending.
        assert!(matches!(p.adoption, Load::Loading));
    });
}

#[gpui_kit::test]
fn coding_agents_with_no_session_in_the_range_and_no_own_plan_row_draw(cx: &mut TestAppContext) {
    let (page, gateway, window) = coding_agents(cx, MANAGER);
    settle(sessions_by_day(&gateway), Ok(sessions_empty()), cx);
    settle(own_plan(&gateway), Ok(own_plan_none()), cx);
    draw(cx, window);
    page.read_with(cx, |p, _| {
        assert!(matches!(&p.org.sessions, Load::Ready(Some(s)) if s.totals.started == 0));
        assert!(matches!(&p.org.own_plan, Load::Ready(Some(u)) if u.groups.is_empty()));
    });
}

#[gpui_kit::test]
fn coding_agents_sessions_that_none_ended_draw_not_measured_figures(cx: &mut TestAppContext) {
    let (page, gateway, window) = coding_agents(cx, MANAGER);
    settle(sessions_by_day(&gateway), Ok(sessions_none_ended()), cx);
    settle(sessions_by_agent(&gateway), Ok(sessions_none_ended()), cx);
    settle(sessions_by_route(&gateway), Ok(sessions_none_ended()), cx);
    draw(cx, window);
    page.read_with(cx, |p, _| {
        assert!(matches!(&p.org.sessions, Load::Ready(Some(s)) if s.totals.success_rate.is_none()));
    });
}

#[gpui_kit::test]
fn a_failed_read_of_one_coding_agents_table_does_not_stop_the_others_drawing(cx: &mut TestAppContext) {
    let (page, gateway, window) = coding_agents(cx, MANAGER);
    settle(
        sessions_by_day(&gateway),
        Ok(session_stats_by("day", "org", ["2026-12-01", "2026-12-03"])),
        cx,
    );
    settle(sessions_by_agent(&gateway), Err(gateway_error(500, None)), cx);
    settle(
        sessions_by_route(&gateway),
        Err(Error::Transport(Transport::Timeout)),
        cx,
    );
    settle(own_plan(&gateway), Err(gateway_error(500, None)), cx);
    draw(cx, window);
    page.read_with(cx, |p, _| {
        assert!(matches!(p.org.sessions, Load::Ready(Some(_))));
        assert_eq!(failure(&p.org.by_agent).as_deref(), Some("boom"));
        assert!(failure(&p.org.by_route).is_some());
        assert_eq!(failure(&p.org.own_plan).as_deref(), Some("boom"));
    });
}

#[gpui_kit::test]
fn a_failed_sessions_read_fails_the_coding_agents_tab(cx: &mut TestAppContext) {
    let (page, gateway, window) = coding_agents(cx, MANAGER);
    settle(sessions_by_day(&gateway), Err(gateway_error(500, None)), cx);
    draw(cx, window);
    page.read_with(cx, |p, _| assert_eq!(failure(&p.org.sessions).as_deref(), Some("boom")));
}

/* ------------------------------------------------------------------ the page: late answers */

#[gpui_kit::test]
fn a_late_answer_for_an_old_range_or_a_changed_account_is_dropped(cx: &mut TestAppContext) {
    let (page, gateway, window) = signed_in(cx, MANAGER);
    page.update(cx, |p, cx| p.set_tab(Tab::Cloud, cx));
    let old_day = take_where(&gateway, "cloud by day", is(CLOUD, "groupBy=day"));
    page.update(cx, |p, cx| p.set_range(Range::Last(7), cx));
    let new_day = take_where(&gateway, "cloud by day for the new range", is(CLOUD, "groupBy=day"));
    settle(old_day, Ok(cloud_day_body()), cx);
    page.read_with(cx, |p, _| {
        assert!(
            matches!(p.org.cloud, Load::Loading),
            "an answer for the old range must not land"
        );
    });
    settle(new_day, Ok(cloud_zero_body()), cx);
    page.read_with(cx, |p, _| {
        assert!(matches!(&p.org.cloud, Load::Ready(Some(usage)) if usage.totals.sessions == 0));
    });
    draw(cx, window);

    page.update(cx, |p, cx| p.set_tab(Tab::Artifacts, cx));
    let artifacts = take_where(&gateway, "artifacts", |path| path.starts_with(ARTIFACTS));
    *gateway.marker.lock().unwrap() = Some("account-b".into());
    settle(artifacts, Ok(artifacts_body()), cx);
    page.read_with(cx, |p, _| {
        assert!(
            matches!(p.org.artifacts, Load::Loading),
            "an answer for the old account must not land"
        );
    });
}
