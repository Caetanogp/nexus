use super::*;

#[test]
fn a_notice_with_the_turn_error_text_shows_once_in_that_turn() {
    let reason = "The session could not start.";
    let start = |id: &str| WbEvent::TurnStart { turn_id: id.into() };
    let end = |id: &str| WbEvent::TurnEnd {
        turn_id: id.into(),
        status: TurnStatus::Error,
        cost_usd: None,
        duration_ms: 0,
        error: Some(reason.into()),
        cursor: None,
    };
    let rows = blocks([
        (1, start("first")),
        (2, WbEvent::Notice { text: reason.into() }),
        (
            3,
            WbEvent::Notice {
                text: "Other notice".into(),
            },
        ),
        (4, end("first")),
        (5, start("second")),
        (6, end("second")),
    ]);
    let messages: Vec<_> = rows
        .iter()
        .filter(|row| matches!(row, Block::Notice(_) | Block::Error(..)))
        .cloned()
        .collect();
    assert_eq!(
        messages,
        [
            Block::Notice(reason.into()),
            Block::Notice("Other notice".into()),
            Block::Error(reason.into(), None),
        ]
    );
    assert_eq!(
        rows.iter()
            .filter(|row| matches!(
                row,
                Block::Turn {
                    status: TurnStatus::Error,
                    ..
                }
            ))
            .count(),
        2,
    );
}
