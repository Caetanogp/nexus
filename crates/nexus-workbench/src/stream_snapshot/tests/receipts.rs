use super::{Instant, Live, Out, WbEvent, Workbench, fixture};
use crate::driver::InputOrigin;
use std::sync::Arc;

const PERSON_RECEIPT_SEQ: i64 = 30;

fn same_text_receipt_fixture(notice_first: bool) -> (Workbench, Arc<Live>) {
    let (wb, _, live) = fixture();
    wb.begin_own_turn("side", &live).expect("active turn");
    let mut state = live.state();
    for seq in if notice_first {
        [None, Some(PERSON_RECEIPT_SEQ)]
    } else {
        [Some(PERSON_RECEIPT_SEQ), None]
    } {
        state.unreserved_steers.sent(seq, "same");
        match seq {
            Some(seq) => state.unread.push_back((seq, "same".into())),
            None => {
                state.steered_notices.push(
                    "same".into(),
                    crate::steered_notices::NoticeKind::Watch,
                    None,
                    None,
                    Instant::now(),
                );
                state.steered_notices.sent("same");
            }
        }
    }
    drop(state);
    (wb, live)
}

fn person_receipts(wb: &Workbench) -> usize {
    wb.reader()
        .events_after("side", 0)
        .expect("transcript")
        .iter()
        .filter(|row| {
            matches!(
                row.event,
                WbEvent::Read {
                    seq: PERSON_RECEIPT_SEQ
                }
            )
        })
        .count()
}

#[tokio::test(start_paused = true)]
async fn a_person_receipt_cannot_acknowledge_a_notice_with_the_same_text() {
    for notice_first in [true, false] {
        let (wb, live) = same_text_receipt_fixture(notice_first);
        wb.handle(
            "side",
            &live,
            Out::Taken {
                texts: vec!["same".into()],
            },
        )
        .expect("ambiguous text receipt");
        assert_eq!(person_receipts(&wb), 1);
        let mut state = live.state();
        assert!(
            state.steered_notices.holds(),
            "the person's text must leave the watch notice pending"
        );
        state.unreserved_steers.ended_turn();
        assert!(state.unreserved_steers.crossed_result);
    }
}

#[tokio::test(start_paused = true)]
async fn two_equal_parts_confirm_the_person_and_watch_notice() {
    for notice_first in [true, false] {
        let (wb, live) = same_text_receipt_fixture(notice_first);
        wb.handle(
            "side",
            &live,
            Out::Taken {
                texts: vec!["same".into(), "same".into()],
            },
        )
        .expect("joined text receipt with equal parts");
        assert_eq!(person_receipts(&wb), 1);
        let mut state = live.state();
        assert!(!state.steered_notices.holds());
        assert!(state.unreserved_steers.notices.is_empty());
        state.unreserved_steers.ended_turn();
        assert!(!state.unreserved_steers.crossed_result);
    }
}

#[tokio::test(start_paused = true)]
async fn a_distinct_notice_in_a_joined_text_receipt_still_confirms() {
    let (wb, live) = same_text_receipt_fixture(true);
    {
        let mut state = live.state();
        state.steered_notices.push(
            "different".into(),
            crate::steered_notices::NoticeKind::Watch,
            None,
            None,
            Instant::now(),
        );
        state.steered_notices.sent("different");
        state.unreserved_steers.sent(None, "different");
    }
    wb.handle(
        "side",
        &live,
        Out::Taken {
            texts: vec!["different".into(), "same".into()],
        },
    )
    .expect("joined text receipt");
    assert_eq!(person_receipts(&wb), 1);
    let mut state = live.state();
    assert!(state.steered_notices.holds());
    assert_eq!(state.unreserved_steers.notices, ["same"]);
    assert!(state.steered_notices.take_sent("different").is_none());
    assert!(matches!(
        state.steered_notices.take_sent("same"),
        Some(crate::steered_notices::NoticeKind::Watch)
    ));
}

#[tokio::test(start_paused = true)]
async fn exact_mixed_receipts_settle_both_inputs() {
    for notice_first in [true, false] {
        let (wb, live) = same_text_receipt_fixture(notice_first);
        let older = (PERSON_RECEIPT_SEQ - 1, String::from("same"));
        live.state().unread.push_front(older.clone());
        let mut origins = vec![
            InputOrigin::Message(PERSON_RECEIPT_SEQ),
            InputOrigin::Notice("same".into()),
        ];
        if notice_first {
            origins.reverse();
        }
        wb.handle("side", &live, Out::InputConfirmed { origins })
            .expect("exact mixed receipt");

        assert_eq!(person_receipts(&wb), 1);
        let mut state = live.state();
        assert_eq!(state.unread, [older]);
        assert!(!state.steered_notices.holds());
        assert!(state.unreserved_steers.notices.is_empty());
        state.unreserved_steers.ended_turn();
        assert!(!state.unreserved_steers.crossed_result);
    }
}

#[tokio::test(start_paused = true)]
async fn exact_notice_before_person_receipts_stay_separate() {
    let (wb, live) = same_text_receipt_fixture(true);
    wb.handle(
        "side",
        &live,
        Out::InputConfirmed {
            origins: vec![InputOrigin::Notice("same".into())],
        },
    )
    .expect("exact notice receipt");

    assert_eq!(person_receipts(&wb), 0);
    {
        let state = live.state();
        assert_eq!(state.unread, [(PERSON_RECEIPT_SEQ, String::from("same"))]);
        assert!(!state.steered_notices.holds());
        assert!(state.unreserved_steers.notices.is_empty());
    }

    wb.handle(
        "side",
        &live,
        Out::InputConfirmed {
            origins: vec![InputOrigin::Message(PERSON_RECEIPT_SEQ)],
        },
    )
    .expect("exact person receipt");

    assert_eq!(person_receipts(&wb), 1);
    let mut state = live.state();
    assert!(state.unread.is_empty());
    state.unreserved_steers.ended_turn();
    assert!(!state.unreserved_steers.crossed_result);
}
