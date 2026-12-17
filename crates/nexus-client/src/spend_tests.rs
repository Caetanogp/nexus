use super::*;

#[test]
fn paths_name_each_route_once_and_encode_segments() {
    assert_eq!(call("c 1/2"), "/v1/spend/calls/c%201%2F2");
    assert_eq!(person_budget("user_1'"), "/v1/people/user_1%27/budget");
    assert_eq!(limit_manager("u 1"), "/v1/budgets/limit-managers/u%201");
}
