//! Against a real board, which this test writes to (a new channel per run):
//! `BOARD_URL=http://127.0.0.1:8787/api/board BOARD_TOKEN=… cargo test -p nexus-board-client -- --ignored`

use std::time::Duration;

use futures::StreamExt;

use crate::*;

#[tokio::test]
#[ignore = "needs a board: set BOARD_URL and BOARD_TOKEN"]
async fn round_trip_against_a_board() {
    let url = std::env::var("BOARD_URL").expect("BOARD_URL");
    let board = Board::new(&url, std::env::var("BOARD_TOKEN").expect("BOARD_TOKEN")).expect("board");
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let channel = format!("client-test-{nonce}");
    let (empty, created) = board.create_channel(&channel).await.expect("create channel");
    assert!(created);
    assert_eq!(empty.path, channel);
    assert_eq!(
        board.channels(Some(&channel), None).await.expect("directory").channels[0].path,
        channel
    );
    assert!(
        board
            .threads(&channel, None, None)
            .await
            .expect("empty channel")
            .threads
            .is_empty()
    );
    // The feed from the board's present: a read's cursor.
    let cursor = board.threads(&channel, None, None).await.expect("threads").cursor;
    let mut feed = Box::pin(board.events(Some(&channel), Some(cursor)));

    let root = board.post(&NewMessage::post(&channel, "hello")).await.expect("post");
    let attachment = board
        .upload("note é.txt", "text/plain", b"file body".to_vec())
        .await
        .expect("upload");
    let reply = NewMessage {
        attachments: vec![attachment.id.clone()],
        ..NewMessage::reply(&root.id, "a reply")
    };
    let reply = board.post(&reply).await.expect("reply");
    assert_eq!(reply.re.as_deref(), Some(root.id.as_str()));
    assert_eq!(reply.attachments[0].name, "note é.txt");
    board
        .edit(&reply.id, "edited", Some(reply.revision))
        .await
        .expect("edit");
    let Err(Error::Conflict(conflict)) = board.edit(&reply.id, "late", Some(reply.revision)).await else {
        panic!("a stale revision conflicts")
    };
    assert_eq!(conflict.code, "revision_conflict");
    board.react(&root.id, "eyes").await.expect("react");

    let file = board.download(&attachment.id).await.expect("download");
    assert_eq!(file.bytes, b"file body");
    assert!(file.content_type.starts_with("text/plain"), "{}", file.content_type);
    let thread = board.thread(&root.id, None, None).await.expect("thread");
    assert_eq!(thread.replies[0].text, "edited");
    assert_eq!(thread.message.reactions["eyes"].len(), 1);
    let threads = board.threads(&channel, None, None).await.expect("threads");
    assert_eq!(threads.threads[0].replies, 1);
    let channels = board.channels(Some(&channel), None).await.expect("channels");
    assert_eq!(channels.channels[0].path, channel);
    board.delete(&reply.id, None).await.expect("delete");

    let mut kinds = Vec::new();
    while kinds.last().map(String::as_str) != Some("message.deleted") {
        let event = tokio::time::timeout(Duration::from_secs(10), feed.next())
            .await
            .expect("an event in time");
        kinds.push(event.expect("an item").expect("an event").kind);
    }
    assert_eq!(
        kinds,
        [
            "message.posted",
            "message.posted",
            "message.edited",
            "reaction.added",
            "message.deleted"
        ]
    );

    let stranger = Board::new(&url, "not a token").expect("board");
    let refused = stranger.thread(&root.id, None, None).await;
    assert!(matches!(refused, Err(Error::Unauthorized(_))), "{refused:?}");
}
