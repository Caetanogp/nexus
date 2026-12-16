use super::*;

#[test]
fn paths_name_each_route_once_and_encode_segments() {
    assert_eq!(token("tok 1'"), "/v1/auth/tokens/tok%201'");
    assert_eq!(referrals_after("a b/c"), "/v1/referrals?cursor=a%20b%2Fc");
    assert_eq!(member_role("user_1/x"), "/v1/orgs/members/user_1%2Fx/role");
    assert_eq!(member("u'1"), "/v1/orgs/members/u%271");
    assert_eq!(domain("d 1"), "/v1/orgs/domains/d%201");
}
