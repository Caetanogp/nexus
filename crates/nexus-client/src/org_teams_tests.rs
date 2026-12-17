use super::*;

#[test]
fn paths_name_each_route_once_and_encode_segments() {
    assert_eq!(team("my team"), "/v1/teams/my%20team");
    assert_eq!(remove("a", false), "/v1/teams/a");
    assert_eq!(remove("a/b", true), "/v1/teams/a%2Fb?cascade=1");
    assert_eq!(members("a"), "/v1/teams/a/members");
    assert_eq!(member("a", "u 1"), "/v1/teams/a/members/u%201");
    assert_eq!(budget("a b"), "/v1/teams/a%20b/budget");
    assert_eq!(cancel_pending_email("a+b@x.io"), "/v1/teams/pending?email=a%2Bb%40x.io");
    assert_eq!(cancel_pending_entry("p'1"), "/v1/teams/pending?id=p%271");
}
