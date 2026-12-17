use super::*;

#[test]
fn paths_name_each_route_once() {
    assert_eq!(replace_key("openai"), "/v1/keys/providers/openai/replace");
    assert_eq!(remove_key("openai"), "/v1/keys/providers/openai/remove");
}
