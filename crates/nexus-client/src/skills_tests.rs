use super::*;

#[test]
fn paths_name_each_route_once_and_encode_ids() {
    assert_eq!(skill("a b'"), "/v1/skills/a+b%27");
    assert_eq!(promotion("a b'"), "/v1/skill-promotions/a%20b'");
}

#[test]
fn promotions_add_only_the_filters_that_are_set() {
    assert_eq!(promotions(false, "all", None), "/v1/skill-promotions?limit=50");
    assert_eq!(
        promotions(true, "pending review", Some("c/1")),
        "/v1/skill-promotions?limit=50&mine=true&state=pending%20review&cursor=c%2F1"
    );
}
