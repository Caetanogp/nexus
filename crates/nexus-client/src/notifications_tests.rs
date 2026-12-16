use super::*;

#[test]
fn paths_name_each_route_once_and_encode_segments() {
    assert_eq!(mark("n/1", "read"), "/v1/notifications/n%2F1/read");
}

#[test]
fn pages_put_the_cursor_before_the_unread_filter() {
    assert_eq!(page(None, false), "/v1/notifications");
    assert_eq!(page(None, true), "/v1/notifications?unread=true");
    assert_eq!(page(Some("a b"), false), "/v1/notifications?cursor=a%20b");
    assert_eq!(page(Some("c"), true), "/v1/notifications?cursor=c&unread=true");
    assert_eq!(unread_after("a b"), "/v1/notifications?unread=true&cursor=a%20b");
}
