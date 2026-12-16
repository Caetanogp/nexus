use super::*;
use serde_json::json;

#[test]
fn the_company_bots_path_clamps_its_window() {
    assert_eq!(org_bots(None), "/v1/orgs/bots");
    assert_eq!(org_bots(Some(0)), "/v1/orgs/bots?days=1");
    assert_eq!(org_bots(Some(30)), "/v1/orgs/bots?days=30");
    assert_eq!(org_bots(Some(900)), "/v1/orgs/bots?days=365");
}

#[test]
fn company_bots_read_with_their_spend_and_idle_flag() {
    let list = read_org_bots(&json!({"windowStart": "2026-11-11T00:00:00Z", "bots": [
        {"id": "bot_1", "name": "Dependency Bump", "createdBy": "u1", "createdAt": "2026-10-02T00:00:00Z",
         "spendWindowMicros": 118_000_000u64, "spendTotalMicros": 400_000_000u64, "lastRunAt": "2026-12-08T08:00:00Z",
         "idle": false},
        {"id": "bot_2", "name": "Onboarding Buddy", "createdBy": "u3", "createdAt": "2026-09-08T00:00:00Z",
         "spendWindowMicros": 0, "spendTotalMicros": 0, "idle": true, "idleSince": "2026-11-02T00:00:00Z"},
        {"name": "no id"}
    ]}));
    assert_eq!(list.window_start, "2026-11-11T00:00:00Z");
    assert_eq!(list.bots.len(), 2);
    assert_eq!(list.bots[0].spend_window_micros, 118_000_000);
    assert!(list.bots[1].idle);
    assert_eq!(list.bots[1].idle_since.as_deref(), Some("2026-11-02T00:00:00Z"));
    assert_eq!(read_org_bots(&json!([])).bots, Vec::new());
}

#[test]
fn a_team_policy_reads_its_own_items_and_the_effective_ones() {
    let policy = read_policy(&json!({"scope": "team", "team": "contractors", "enabled": false,
        "trustCap": "trusted", "crossOwnerMessaging": true, "default": false,
        "effective": {"enabled": false, "trustCap": "replies", "crossOwnerMessaging": true}}))
    .expect("a policy");
    assert_eq!(policy.scope, PolicyScope::Team);
    assert_eq!(policy.team.as_deref(), Some("contractors"));
    assert!(!policy.own.enabled);
    assert_eq!(policy.own.trust_cap, BotTrustLevel::Trusted);
    assert_eq!(policy.effective.map(|e| e.trust_cap), Some(BotTrustLevel::Replies));
    assert_eq!(read_policy(&json!({"enabled": true})), None);
}

#[test]
fn a_policy_change_sends_only_the_items_set() {
    let change = SetBotsPolicy {
        trust_cap: Some(BotTrustLevel::AskFirst),
        ..Default::default()
    };
    assert_eq!(
        serde_json::to_value(&change).expect("serializes"),
        json!({"trustCap": "ask_first"})
    );
}
