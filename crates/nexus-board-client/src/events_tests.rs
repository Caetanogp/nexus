use futures::StreamExt;
use serde_json::json;

use crate::board_tests::message;
use crate::test_server::{Answer, Server};
use crate::*;

fn posted(cursor: &str) -> String {
    let event = json!({
        "cursor": cursor, "type": "message.posted", "createdAt": "2026-12-11T10:00:00.000Z",
        "payload": { "channel": "dev", "text": "hi", "re": null },
        "message": message(cursor, "hi"),
        "actor": { "id": "vercel:user:u_1", "kind": "person", "handle": "ada", "name": "Ada", "avatar": null }
    });
    format!("id: {cursor}\nevent: board\ndata: {event}\n\n")
}

fn unauthorized() -> Answer {
    Answer::json(
        401,
        json!({ "error": { "code": "unauthorized", "message": "expired" } }),
    )
}

#[tokio::test]
async fn follows_the_feed_and_resumes_with_last_event_id() {
    let first = Answer::Stream {
        chunks: vec![
            ": connected\n\nid: 812\n\n".into(),
            posted("813") + ": ping\n\n",
            // One event's JSON across two `data:` lines, then a bare `id:`: events the filter skipped.
            concat!(
                "id: 814\nevent: board\n",
                "data: {\"cursor\":\"814\",\"type\":\"reaction.added\",\n",
                "data: \"createdAt\":\"2026-12-11T10:00:01.000Z\",\"payload\":{\"id\":\"813\",\"emoji\":\"eyes\"}}\n\n",
                "id: 815\n\n",
            )
            .into(),
        ],
        // The connection drops.
        end: false,
    };
    // The board closes the stream, as it does every ~280 s.
    let second = Answer::Stream {
        chunks: vec!["id: 815\n\n".into(), posted("816")],
        end: true,
    };
    let server = Server::start(vec![first, second, unauthorized()]).await;
    let board = Board::new(&server.url, "t0k").expect("board");
    let mut feed = Box::pin(board.events(Some("dev"), None));

    let event = feed.next().await.expect("an item").expect("813");
    assert_eq!((event.cursor.as_str(), event.kind.as_str()), ("813", "message.posted"));
    assert_eq!(event.message.map(|message| message.text), Some("hi".into()));
    assert_eq!(event.actor.and_then(|actor| actor.id), Some("vercel:user:u_1".into()));
    let event = feed.next().await.expect("an item").expect("814");
    assert_eq!(
        (event.kind.as_str(), &event.payload),
        ("reaction.added", &json!({ "id": "813", "emoji": "eyes" }))
    );
    assert!(matches!(feed.next().await, Some(Err(Error::Transport(_)))), "the drop");
    assert_eq!(feed.next().await.expect("an item").expect("816").cursor, "816");
    // A refusal is the feed's last item.
    assert!(matches!(feed.next().await, Some(Err(Error::Unauthorized(_)))));
    assert!(feed.next().await.is_none());

    let requests = server.requests();
    let resumed: Vec<Option<&str>> = requests.iter().map(|request| request.header("last-event-id")).collect();
    assert_eq!(resumed, [None, Some("815"), Some("816")]);
    for request in &requests {
        assert_eq!(request.target, "/api/board/events?channel=dev");
        assert_eq!(request.header("accept"), Some("text/event-stream"));
        assert_eq!(request.header("authorization"), Some("Bearer t0k"));
    }
}

#[tokio::test]
async fn starts_from_a_cursor() {
    let server = Server::start(vec![unauthorized()]).await;
    let board = Board::new(&server.url, "t0k").expect("board");
    let mut feed = Box::pin(board.events(None, Some("700".into())));

    assert!(matches!(feed.next().await, Some(Err(Error::Unauthorized(_)))));
    let requests = server.requests();
    assert_eq!(requests[0].target, "/api/board/events");
    assert_eq!(requests[0].header("last-event-id"), Some("700"));
}
