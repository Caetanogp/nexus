use super::*;

#[test]
fn paths_name_each_route_once_and_encode_segments() {
    assert_eq!(team("a b"), "/v1/policies/teams/a%20b");
    assert_eq!(team_controls("a/b"), "/v1/policies/teams/a%2Fb/controls");
}
