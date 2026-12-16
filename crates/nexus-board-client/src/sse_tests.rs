use super::*;

fn frame(id: Option<&str>, event: &str, data: &str) -> Frame {
    Frame {
        id: id.map(str::to_string),
        event: event.to_string(),
        data: data.to_string(),
    }
}

/// The board's feed as its docs show it, with a two-line data field and CRLF in one block.
const FEED: &str = concat!(
    ": connected\n\n",
    "id: 812\n\n",
    "id: 813\nevent: board\ndata: {\"a\":1}\n\n",
    ": ping\n\n",
    "id: 814\r\nevent: board\r\ndata: line one\r\ndata:line two\r\n\r\n",
    "retry: 100\nid:815\n\n",
    "data: never ended",
);

#[test]
fn reads_ids_events_multi_line_data_and_skips_comments_split_anywhere() {
    let want = vec![
        frame(Some("812"), "", ""),
        frame(Some("813"), "board", "{\"a\":1}"),
        frame(Some("814"), "board", "line one\nline two"),
        frame(Some("815"), "", ""),
    ];
    for size in 1..=FEED.len() {
        let mut parser = Parser::default();
        let frames: Vec<Frame> = FEED
            .as_bytes()
            .chunks(size)
            .flat_map(|chunk| parser.push(chunk))
            .collect();
        assert_eq!(frames, want, "split every {size} bytes");
    }
}

#[test]
fn an_empty_data_line_is_an_event_and_a_block_without_data_or_id_is_not() {
    let mut parser = Parser::default();
    assert_eq!(parser.push(b"event: board\n\n"), vec![]);
    assert_eq!(parser.push(b"data:\n\n"), vec![frame(None, "", "")]);
    // The event name of a dropped block doesn't leak into the next one.
    assert_eq!(parser.push(b"event: x\n\ndata: y\n\n"), vec![frame(None, "", "y")]);
}
