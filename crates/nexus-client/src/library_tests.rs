use super::*;

#[test]
fn paths_name_each_route_once_and_encode_ids() {
    assert_eq!(ARTIFACTS, "/v1/artifacts");
    assert_eq!(SHARED_WITH_ME, "/v1/artifacts?scope=shared_with_me&limit=50");
    assert_eq!(SHARED_BY_ME, "/v1/artifacts?scope=shared_by_me&status=all&limit=50");
    assert_eq!(PAGES_LIST, "/v1/pages?limit=100");
    assert_eq!(
        search("a b&c"),
        "/v1/search?q=a%20b%26c&types=chats,artifacts,people,teams,models&limit=6"
    );
    assert_eq!(artifact("a b'"), "/v1/artifacts/a%20b'");
    assert_eq!(artifact_form("a b'"), "/v1/artifacts/a+b%27");
    assert_eq!(artifact_markdown("a b"), "/v1/artifacts/a%20b.md");
    assert_eq!(artifact_frame("a b"), "/v1/artifacts/a%20b/frame");
    assert_eq!(artifact_access_form("a b"), "/v1/artifacts/a+b/access");
    assert_eq!(artifact_remix("a b"), "/v1/artifacts/a%20b/remix");
    assert_eq!(
        page_export("p 1", "html", 2),
        "/v1/pages/p%201/export?format=html&version=2"
    );
    assert_eq!(
        shares_of_session("s 1"),
        "/v1/artifacts?scope=shared_by_me&session=s%201&status=active&limit=50"
    );
    assert_eq!(page("p 1"), "/v1/pages/p%201");
    assert_eq!(page_share("p 1"), "/v1/pages/p%201/share");
    assert_eq!(page_frame("p 1", 3), "/v1/pages/p%201/versions/3/frame");
    assert_eq!(page_frame("p 1", "latest"), "/v1/pages/p%201/versions/latest/frame");
    assert_eq!(page_source("p 1", 3), "/v1/pages/p%201/versions/3/source");
    assert_eq!(page_boards_ask("p 1"), "/v1/pages/p%201/boards/ask");
}
