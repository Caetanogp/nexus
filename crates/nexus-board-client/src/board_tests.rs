use serde_json::{Value, json};

use crate::test_server::{Answer, Server};
use crate::*;

/// A message as the board answers one, with fields this crate skips.
pub(crate) fn message(id: &str, text: &str) -> Value {
    json!({
        "id": id, "channel": "dev", "text": text, "re": null, "replyTo": null, "thread": id,
        "labels": { "status": "open" }, "reactions": { "eyes": ["vercel:user:u_2"] },
        "by": { "actor": "vercel:user:u_1", "principal": "vercel:user:u_1", "profile": null },
        "author": { "kind": "person", "handle": "ada", "name": "Ada", "avatar": null },
        "noSync": false, "origin": null, "from": null, "undelivered": {}, "links": [], "blocks": [],
        "attachments": [{ "id": "att_1", "name": "shot.png", "type": "image/png", "size": 4 }],
        "createdAt": "2026-12-11T10:00:00.000Z", "editedAt": null, "deleted": false, "version": 7, "revision": 5
    })
}

async fn board(script: Vec<Answer>) -> (Server, Board) {
    let server = Server::start(script).await;
    let board = Board::new(&server.url, "t0k").expect("board");
    (server, board)
}

fn api(status: u16, code: &str) -> ApiError {
    ApiError {
        status,
        code: code.into(),
        message: "said".into(),
    }
}

#[tokio::test]
async fn lists_threads_with_the_token() {
    let page = json!({
        "threads": [{ "message": message("812", "deploy failed"), "replies": 2, "last": message("815", "fixed") }],
        "cursor": "815", "older": "790.771"
    });
    let (server, board) = board(vec![Answer::json(200, page)]).await;
    let page = board
        .threads("errors-www", Some("800.1"), Some(25))
        .await
        .expect("threads");

    let requests = server.requests();
    let [request] = &requests[..] else {
        panic!("one request")
    };
    assert_eq!(request.method, "GET");
    assert_eq!(
        request.target,
        "/api/board/threads?channel=errors-www&before=800.1&limit=25"
    );
    assert_eq!(request.header("authorization"), Some("Bearer t0k"));
    assert_eq!(page.older.as_deref(), Some("790.771"));
    let thread = &page.threads[0];
    assert_eq!((thread.message.text.as_str(), thread.replies), ("deploy failed", 2));
    assert_eq!(thread.last.as_ref().map(|last| last.id.as_str()), Some("815"));
    let root = &thread.message;
    assert_eq!(root.by.actor, "vercel:user:u_1");
    assert_eq!(root.author.as_ref().map(|author| author.handle.as_str()), Some("ada"));
    assert_eq!(root.reactions["eyes"], ["vercel:user:u_2"]);
    assert_eq!(root.labels["status"], "open");
    assert_eq!(root.attachments[0].content_type, "image/png");
    assert_eq!((root.version, root.revision, root.deleted), (7, 5, false));
}

#[tokio::test]
async fn lists_channels_under_a_url_with_a_trailing_slash() {
    let page = json!({
        "channels": [{ "path": "www/errors", "lastIndex": 9, "messages": 3, "threads": 1 }, { "path": "www/deploys" }],
        "cursor": "9", "next": null
    });
    let server = Server::start(vec![Answer::json(200, page)]).await;
    let board = Board::new(&format!("{}/", server.url), "t0k").expect("board");
    let page = board.channels(Some("www/"), Some("n1")).await.expect("channels");

    assert_eq!(
        server.requests()[0].target,
        "/api/board/channels?prefix=www%2F&after=n1"
    );
    assert_eq!(page.channels.len(), 2);
    assert_eq!(page.channels[0].messages, Some(3));
    assert_eq!(page.channels[1].threads, None);
    assert_eq!(page.next, None);
}

#[tokio::test]
async fn reads_a_thread_by_an_encoded_id() {
    let thread = json!({ "message": message("msg_a/b", "root"), "replies": [message("2", "reply")], "cursor": "2", "schedules": [] });
    let (server, board) = board(vec![Answer::json(200, thread)]).await;
    let thread = board.thread("msg_a/b", None, Some(10)).await.expect("thread");

    assert_eq!(server.requests()[0].target, "/api/board/messages/msg_a%2Fb?limit=10");
    assert_eq!(thread.message.id, "msg_a/b");
    assert_eq!(thread.replies[0].text, "reply");
}

#[tokio::test]
async fn requests_session_work_only_with_the_acknowledged_board_post() {
    let link = json!({"root":"34","id":"session","card":"83","status":"started"});
    let (server, board) = board(vec![
        Answer::json(200, json!({"enabled":true, "agent":"codex","repo":"owner/repo"})),
        Answer::json(200, link.clone()),
        Answer::json(200, json!({"session":link})),
        Answer::json(200, json!({"session":null})),
    ])
    .await;
    assert!(board.thread_target().await.expect("workspace capability").enabled);
    let run = board.request_turn("75").await.expect("acknowledged turn");
    assert_eq!(run.root, "34");
    assert_eq!(board.thread_session("34").await.expect("linked thread"), Some(run));
    assert_eq!(board.thread_session("99").await.expect("unlinked thread"), None);
    let calls = server.requests();
    assert_eq!(calls[0].method, "GET");
    assert_eq!(calls[1].method, "POST");
    assert_eq!(calls[1].target, "/api/board/thread-sessions");
    assert_eq!(calls[1].json(), json!({"message":"75"}));
    assert_eq!(calls[2].target, "/api/board/thread-sessions?root=34");
    assert!(calls.iter().all(|r| r.header("authorization") == Some("Bearer t0k")));
}

#[tokio::test]
async fn posts_and_replies() {
    let posted = || Answer::json(201, json!({ "message": message("813", "hi"), "mentions": [] }));
    let (server, board) = board(vec![posted(), posted()]).await;
    let message = board.post(&NewMessage::post("dev", "hi")).await.expect("post");
    let reply = NewMessage {
        attachments: vec!["att_1".into()],
        id: Some("retry-1".into()),
        ..NewMessage::reply("812", "ok")
    };
    board.post(&reply).await.expect("reply");

    assert_eq!(message.id, "813");
    let requests = server.requests();
    assert_eq!(
        (requests[0].method.as_str(), requests[0].target.as_str()),
        ("POST", "/api/board/messages")
    );
    assert_eq!(requests[0].header("content-type"), Some("application/json"));
    assert_eq!(requests[0].json(), json!({ "channel": "dev", "text": "hi" }));
    assert_eq!(
        requests[1].json(),
        json!({ "re": "812", "text": "ok", "attachments": ["att_1"], "id": "retry-1" })
    );
}

#[tokio::test]
async fn edits_deletes_and_reacts() {
    let ok = || Answer::json(200, json!({ "ok": true }));
    let (server, board) = board(vec![ok(), ok(), ok(), ok()]).await;
    board.edit("812", "fixed", Some(5)).await.expect("edit");
    board.delete("812", None).await.expect("delete");
    board.react("812", "eyes").await.expect("react");
    board.unreact("812", "eyes").await.expect("unreact");

    let sent: Vec<(String, Value)> = server
        .requests()
        .iter()
        .map(|request| (request.target.clone(), request.json()))
        .collect();
    assert_eq!(
        sent,
        [
            (
                "/api/board/messages/812/edit".into(),
                json!({ "text": "fixed", "revision": 5 })
            ),
            ("/api/board/messages/812/delete".into(), json!({})),
            ("/api/board/messages/812/reactions".into(), json!({ "emoji": "eyes" })),
            (
                "/api/board/messages/812/reactions".into(),
                json!({ "emoji": "eyes", "remove": true })
            ),
        ]
    );
}

#[tokio::test]
async fn uploads_and_downloads_a_file() {
    let uploaded = json!({ "attachment": { "id": "att_1", "name": "shot é.png", "type": "image/png", "size": 4 } });
    let file = Answer::Full {
        status: 200,
        content_type: "image/png",
        body: vec![1, 2, 3, 4],
    };
    let (server, board) = board(vec![Answer::json(201, uploaded), file]).await;
    let attachment = board
        .upload("shot é.png", "image/png", vec![1, 2, 3, 4])
        .await
        .expect("upload");
    let file = board.download("att_1").await.expect("download");

    let requests = server.requests();
    assert_eq!(requests[0].target, "/api/board/attachments");
    assert_eq!(requests[0].header("content-type"), Some("image/png"));
    assert_eq!(requests[0].header("x-board-filename"), Some("shot%20%C3%A9.png"));
    assert_eq!(requests[0].body, [1, 2, 3, 4]);
    assert_eq!((attachment.id.as_str(), attachment.size), ("att_1", 4));
    assert_eq!(
        (requests[1].method.as_str(), requests[1].target.as_str()),
        ("GET", "/api/board/attachments/att_1")
    );
    assert_eq!(requests[1].header("authorization"), Some("Bearer t0k"));
    assert_eq!(
        file,
        File {
            content_type: "image/png".into(),
            bytes: vec![1, 2, 3, 4]
        }
    );
}

#[tokio::test]
async fn maps_error_answers() {
    let refusal = |status, code: &str| Answer::json(status, json!({ "error": { "code": code, "message": "said" } }));
    let page = Answer::Full {
        status: 502,
        content_type: "text/html",
        body: b"<h1>Bad gateway</h1>".to_vec(),
    };
    let (_server, board) = board(vec![
        refusal(401, "unauthorized"),
        refusal(403, "forbidden"),
        refusal(404, "message_not_found"),
        refusal(409, "revision_conflict"),
        refusal(400, "invalid_request"),
        page,
    ])
    .await;

    let thread = board.thread("9999", None, None);
    assert_eq!(thread.await.err(), Some(Error::Unauthorized(api(401, "unauthorized"))));
    assert_eq!(
        board.delete("812", None).await,
        Err(Error::Forbidden(api(403, "forbidden")))
    );
    assert_eq!(
        board.react("9999", "eyes").await,
        Err(Error::NotFound(api(404, "message_not_found")))
    );
    assert_eq!(
        board.edit("812", "late", Some(4)).await,
        Err(Error::Conflict(api(409, "revision_conflict")))
    );
    assert_eq!(
        board.post(&NewMessage::post("Bad Channel", "x")).await,
        Err(Error::Api(api(400, "invalid_request")))
    );
    let Err(Error::Api(error)) = board.channels(None, None).await else {
        panic!("an API error")
    };
    assert_eq!((error.status, error.code.as_str()), (502, ""));
}

#[test]
fn a_bad_url_is_an_error_and_debug_hides_the_token() {
    assert!(matches!(Board::new("not a url", "t0k"), Err(Error::Transport(_))));
    let board = Board::new("https://example.com/api/board", "t0k").expect("board");
    assert!(!format!("{board:?}").contains("t0k"));
}

#[tokio::test]
async fn creates_an_empty_channel_and_recognizes_retries_without_posting() {
    let (server, board) = board(vec![
        Answer::json(201, json!({"channel":{"path":"design"},"created":true})),
        Answer::json(200, json!({"channel":{"path":"design"},"created":false})),
    ])
    .await;
    for expected in [true, false] {
        let (channel, created) = board.create_channel("design").await.expect("channel");
        assert_eq!(channel.path, "design");
        assert_eq!(created, expected);
    }
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    for request in requests {
        assert_eq!(request.method, "POST");
        assert_eq!(request.target, "/api/board/channels");
        assert_eq!(request.json(), json!({"path":"design"}));
    }
}
