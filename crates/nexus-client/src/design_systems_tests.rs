use super::*;

#[test]
fn paths_name_each_route_once_and_encode_segments() {
    assert_eq!(one("d 1"), "/v1/design-systems/d%201");
    assert_eq!(make_default("d/1"), "/v1/design-systems/d%2F1/default");
}
