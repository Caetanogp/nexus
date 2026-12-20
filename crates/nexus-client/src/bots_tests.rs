use super::*;
use serde_json::json;

#[test]
fn paths_name_each_route_once_and_encode_segments() {
    assert_eq!(one("bot_1"), "/v1/bots/bot_1");
    assert_eq!(one("a/b"), "/v1/bots/a%2Fb");
    assert_eq!(pause(NEXUS), "/v1/bots/nexus/pause");
    assert_eq!(resume("bot_1"), "/v1/bots/bot_1/resume");
    assert_eq!(memory_grants("bot_1"), "/v1/bots/bot_1/memory/grants");
    assert_eq!(memory_grants("a/b"), "/v1/bots/a%2Fb/memory/grants");
}

#[test]
fn a_bot_s_memory_grants_drop_entries_without_a_project() {
    let grants = read_memory_grants(&json!({ "grants": [
        { "botId": "bot_1", "projectId": "prj_1", "read": true, "write": false },
        { "botId": "bot_1", "read": true }
    ]}));
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].project_id, "prj_1");
    assert!(grants[0].read && !grants[0].write);
}

#[test]
fn runs_and_memory_clamp_their_limits_and_skip_empty_queries() {
    assert_eq!(runs("bot_1", None, None), "/v1/bots/bot_1/runs");
    assert_eq!(runs("bot_1", Some(0), None), "/v1/bots/bot_1/runs?limit=1");
    assert_eq!(runs("bot_1", Some(500), Some("")), "/v1/bots/bot_1/runs?limit=100");
    assert_eq!(
        runs("bot_1", Some(20), Some("brun_9")),
        "/v1/bots/bot_1/runs?limit=20&before=brun_9"
    );
    assert_eq!(memory("bot_1", None, None), "/v1/bots/bot_1/memory");
    assert_eq!(memory("bot_1", Some(200), Some("  ")), "/v1/bots/bot_1/memory?limit=96");
    assert_eq!(
        memory("bot_1", None, Some("deploy fix")),
        "/v1/bots/bot_1/memory?q=deploy+fix"
    );
}

fn bot(id: &str) -> Value {
    json!({
        "id": id, "kind": "custom", "name": "Triage", "job": "Sort new issues", "ownerKind": "person",
        "ownerUserId": "u1", "agent": "claude", "pays": "plan", "runsOn": "cloud", "projects": ["p1"], "skills": [],
        "connectors": [], "audience": "projects", "trust": "ask_first",
        "limits": { "runsPerHour": 20, "maxWorkers": 2 }, "grants": { "merge": false, "deploy": false },
        "paused": true, "pausedReason": "quota", "resumesAt": "2026-12-10T12:00:00Z", "skippedCount": 3,
        "createdAt": "2026-12-01T00:00:00Z", "updatedAt": "2026-12-02T00:00:00Z"
    })
}

#[test]
fn a_bot_reads_as_the_contract_sends_it() {
    let read = read_bot(&bot("bot_1")).expect("a bot");
    assert_eq!(read.id, "bot_1");
    assert_eq!(read.kind, BotKind::Custom);
    assert_eq!(read.pays, Some(BotPays::Plan));
    assert_eq!(read.trust, BotTrustLevel::AskFirst);
    assert_eq!(read.limits.runs_per_hour, 20);
    assert_eq!(read.limits.max_spend_per_run_micros, None);
    assert!(read.paused);
    assert_eq!(read.paused_reason, Some(BotPauseReason::Quota));
    assert!(!BotPauseReason::Quota.by_hand());
    assert_eq!(read.skipped_count, 3);
    // An older Gateway sends no effort and no fast.
    assert_eq!((read.effort, read.fast), (None, None));
}

#[test]
fn effort_and_fast_read_leniently() {
    let mut newer = bot("bot_1");
    newer["effort"] = json!("xhigh");
    newer["fast"] = json!(true);
    let read = read_bot(&newer).expect("a bot");
    assert_eq!((read.effort, read.fast), (Some(BotEffort::Xhigh), Some(true)));
    // A level this client does not know, or a value of the wrong type, never drops the bot.
    newer["effort"] = json!("ultra");
    newer["fast"] = json!("yes");
    let read = read_bot(&newer).expect("a bot");
    assert_eq!((read.effort, read.fast), (Some(BotEffort::Unknown), None));
    assert_eq!(BotEffort::Unknown.as_str(), None);
    newer["effort"] = json!(3);
    assert_eq!(read_bot(&newer).expect("a bot").effort, None);
}

#[test]
fn the_list_drops_what_does_not_read_and_unknown_values_read_as_unknown() {
    let mut newer = bot("bot_2");
    newer["kind"] = json!("team");
    newer["pausedReason"] = json!("holiday");
    let list = read_list(&json!({ "bots": [bot("bot_1"), newer, "not a bot", { "name": "no id" }] }));
    assert_eq!(list.len(), 2);
    assert_eq!(list[1].kind, BotKind::Unknown);
    assert_eq!(list[1].paused_reason, Some(BotPauseReason::Unknown));
    assert!(read_list(&json!([])).is_empty());
}

#[test]
fn runs_and_memory_read_in_gateway_order() {
    let runs = read_runs(&json!({ "runs": [
        { "id": "r2", "botId": "bot_1", "chainId": "c", "hop": 0, "status": "needs_decision", "attempt": 1,
          "readOnly": false, "sessionIds": ["s1"], "spendMicros": 10, "queuedAt": "2026-12-02T00:00:00Z" },
        { "id": "r1", "botId": "bot_1", "status": "done", "queuedAt": "2026-12-01T00:00:00Z",
          "outcomeLine": "Closed 3 issues" },
        { "id": "broken" }
    ]}));
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].status, BotRunStatus::NeedsDecision);
    assert_eq!(runs[1].outcome_line.as_deref(), Some("Closed 3 issues"));

    let memory = read_memory(&json!({ "items": [
        { "kind": "summary", "level": 1, "index": 0, "fromSeq": 0, "toSeq": 9, "text": "Week one" },
        { "kind": "line", "botId": "bot_1", "seq": 10, "line": "Merged #4", "source": "run", "trusted": true,
          "pinned": false, "createdAt": "2026-12-02T00:00:00Z" },
        { "kind": "picture" }
    ]}));
    assert_eq!(memory.len(), 2);
    assert!(matches!(&memory[0], BotMemoryItem::Summary(summary) if summary.to_seq == 9));
    assert!(matches!(&memory[1], BotMemoryItem::Line(line) if line.line == "Merged #4"));
}

#[test]
fn a_run_page_reads_its_cards_and_whether_gateway_pages_by_cursor() {
    use crate::bot_sessions::RunSource;
    let cards = json!([
        { "id": "r2", "botId": "bot_1", "status": "failed", "queuedAt": "2026-12-02T00:00:00Z", "source": "github",
          "message": "PR opened", "reason": { "code": "budget_limit" }, "sessions": [{ "id": "cs_1", "role": "run" }] },
        { "id": "r1", "botId": "bot_1", "status": "done", "queuedAt": "2026-12-01T00:00:00Z", "source": "carrier_pigeon" },
        { "id": "r0", "botId": "bot_1", "status": "done", "queuedAt": "2026-11-30T00:00:00Z", "source": 7 },
        { "botId": "bot_1", "status": "done", "queuedAt": "2026-11-29T00:00:00Z" }
    ]);
    let page = read_run_page(&json!({ "runs": cards, "nextBefore": "r0" }));
    let sources: Vec<_> = page.runs.iter().map(|card| card.source).collect();
    assert_eq!(sources, [Some(RunSource::Github), Some(RunSource::Unknown), None]);
    assert_eq!(page.runs[0].sessions.len(), 1);
    assert_eq!((page.next_before.as_deref(), page.cursor), (Some("r0"), true));

    let last = read_run_page(&json!({ "runs": [], "nextBefore": null }));
    assert_eq!((last.next_before, last.cursor), (None, true));
    let older_gateway = read_run_page(&json!({ "runs": cards }));
    assert_eq!((older_gateway.runs.len(), older_gateway.cursor), (3, false));
}

#[test]
fn a_new_bot_sends_only_what_was_set() {
    let request = CreateBotRequest {
        name: "Triage".into(),
        job: "Sort new issues".into(),
        owner_kind: BotOwnerKind::Company,
        agent: "claude".into(),
        runs_on: BotRunsOn::Cloud,
        pays: Some(BotPays::Credits),
        ..Default::default()
    };
    assert_eq!(
        serde_json::to_value(&request).expect("serializes"),
        json!({ "name": "Triage", "job": "Sort new issues", "ownerKind": "company", "agent": "claude",
                "runsOn": "cloud", "pays": "credits" })
    );
    let request = CreateBotRequest {
        effort: Some(BotEffort::High),
        fast: Some(false),
        ..request
    };
    let sent = serde_json::to_value(&request).expect("serializes");
    assert_eq!((&sent["effort"], &sent["fast"]), (&json!("high"), &json!(false)));
}

#[test]
fn the_switch_forces_bots_on_or_off_and_unset_follows_gateway() {
    for on in ["on", "1", "true", " ON "] {
        assert_eq!(switch(Some(on)), Some(true), "{on}");
    }
    for off in ["off", "0", "false", "Off"] {
        assert_eq!(switch(Some(off)), Some(false), "{off}");
    }
    assert_eq!(switch(None), None);
    assert_eq!(switch(Some("")), None);

    assert!(served(
        &json!({"kind": "person", "features": {"wiki": false, "bots": true}})
    ));
    // Gateway leaves `bots` out with bots off, as an older Gateway does.
    assert!(!served(
        &json!({"kind": "person", "features": {"wiki": false, "apps": true}})
    ));
    assert!(!served(&json!({"features": {"bots": false}})));
    assert!(!served(&json!({"kind": "person"})));
}
