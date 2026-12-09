use super::*;

#[test]
fn paths_name_each_route_once_and_encode_segments() {
    assert_eq!(SPEND, "/v1/spend");
    assert_eq!(CALLS, "/v1/spend/calls");
    assert_eq!(CALLS_EXPORT, "/v1/spend/calls/export");
    assert_eq!(USAGE, "/v1/analytics/usage");
    assert_eq!(USAGE_EXPORT, "/v1/analytics/usage/export");
    assert_eq!(AGENTS, "/v1/analytics/agents");
    assert_eq!(AGENT_SESSIONS, "/v1/analytics/agents/sessions");
    assert_eq!(AGENT_SUBSCRIPTION, "/v1/analytics/agents/subscription");
    assert_eq!(CLOUD_USAGE, "/v1/analytics/cloud");
    assert_eq!(ARTIFACT_USAGE, "/v1/analytics/artifacts");
    assert_eq!(BUDGETS, "/v1/budgets");
    assert_eq!(PERSON_DEFAULT_BUDGET, "/v1/budgets/person-default");
    assert_eq!(OWN_BUDGET, "/v1/people/me/budget");
    assert_eq!(call("c 1/2"), "/v1/spend/calls/c%201%2F2");
    assert_eq!(person_budget("user_1'"), "/v1/people/user_1%27/budget");
    assert_eq!(limit_manager("u 1"), "/v1/budgets/limit-managers/u%201");
}
