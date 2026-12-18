use super::fixture;
use crate::reply_stream::{IDLE_FLUSH, ReplyStreaming};
use crate::{Emit, InterruptSource, StopReason};
use std::{sync::Arc, time::Instant};

#[test]
fn old_producer_cannot_publish_after_replacement() {
    let (wb, owner, old) = fixture();
    wb.set_reply_streaming(ReplyStreaming::Paragraph);
    wb.partial_delta("side", &old, "old-timer", None, "old held reply");
    let fresh = super::producer();
    assert!(wb.unregister("side", &old));
    wb.inner
        .live
        .lock()
        .expect("replacement producer registry")
        .insert("side".into(), fresh.clone());
    wb.partial_delta("side", &fresh, "m", None, "current");

    wb.set_reply_streaming(ReplyStreaming::Word);
    wb.partial_delta("side", &old, "old-immediate", None, "old late delta");
    let due = Instant::now() + IDLE_FLUSH;
    wb.flush_due_replies("side", &old, due);
    wb.finish_replies("side", &old, crate::draft_boundary::DraftTarget::All);

    owner
        .delta_registry
        .set(Arc::downgrade(&wb.inner))
        .expect("watch registry during emission");
    wb.flush_due_replies("side", &fresh, due);
    let emitted = owner.emitted.lock().expect("fixture emissions");
    let deltas: Vec<_> = emitted
        .iter()
        .filter_map(|emit| match emit {
            Emit::Delta(delta) => Some((delta.id.as_str(), delta.text.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(deltas, [("m", "current")]);
}

#[tokio::test(start_paused = true)]
async fn stopping_a_lead_turn_keeps_the_child_snapshot_and_publication() {
    let (wb, owner, live) = fixture();
    live.state().spawned = true;
    wb.set_reply_streaming(ReplyStreaming::Paragraph);
    wb.begin_own_turn("side", &live).expect("open the lead turn");
    wb.partial_delta("side", &live, "child", Some("task"), "child first");
    wb.flush_due_replies("side", &live, Instant::now() + IDLE_FLUSH);
    owner.emitted.lock().expect("fixture emissions").clear();

    wb.partial_delta("side", &live, "lead", None, "lead held");
    wb.partial_delta(
        "side",
        &live,
        "held-child",
        Some("other-task"),
        "second child still held",
    );
    wb.stop_turn("side", InterruptSource::Person).expect("stop the lead");
    {
        let mut emitted = owner.emitted.lock().expect("fixture emissions");
        let flushed: Vec<_> = emitted
            .iter()
            .filter_map(|emit| match emit {
                Emit::Delta(delta) => Some(delta.id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(flushed, ["lead"]);
        emitted.clear();
    }
    wb.partial_delta("side", &live, "late-lead", None, "late lead");
    wb.partial_delta("side", &live, "child", Some("task"), "child first and more");
    wb.flush_due_replies("side", &live, Instant::now() + IDLE_FLUSH);

    let cut = wb.thread_stream("side", 0).expect("child survives the lead stop");
    let messages: Vec<_> = cut
        .messages
        .iter()
        .map(|message| (message.id.as_str(), message.parent.as_deref(), message.text.as_str()))
        .collect();
    assert_eq!(
        messages,
        [
            ("child", Some("task"), "child first and more"),
            ("held-child", Some("other-task"), "second child still held"),
        ]
    );
    let emitted = owner.emitted.lock().expect("fixture emissions");
    let mut deltas: Vec<_> = emitted
        .iter()
        .filter_map(|emit| match emit {
            Emit::Delta(delta) => Some((delta.id.as_str(), delta.text.as_str(), delta.offset)),
            _ => None,
        })
        .collect();
    deltas.sort_unstable();
    assert_eq!(
        deltas,
        [
            ("child", " and more", Some(11)),
            ("held-child", "second child still held", None),
        ]
    );
}

#[test]
fn a_run_stop_flushes_text_received_before_the_reply_boundary() {
    let (wb, owner, live) = fixture();
    wb.set_reply_streaming(ReplyStreaming::Paragraph);
    wb.partial_delta("side", &live, "m", None, "Hello");

    // The output reader can run between claiming the process stop and flushing replies.
    live.state().stop = Some(StopReason::Stop);
    wb.partial_delta("side", &live, "m", None, "Hello world");
    wb.stop_replies(&live);
    wb.partial_delta("side", &live, "m", None, "Hello world and more");
    wb.flush_due_replies("side", &live, Instant::now() + IDLE_FLUSH);

    let emitted = owner.emitted.lock().expect("fixture emissions");
    let deltas: Vec<_> = emitted
        .iter()
        .filter_map(|emit| match emit {
            Emit::Delta(delta) => Some(delta.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(deltas, ["Hello world"]);
}

#[test]
fn a_stop_for_the_previous_turn_leaves_the_current_draft_alone() {
    let (wb, owner, live) = fixture();
    wb.set_reply_streaming(ReplyStreaming::Paragraph);
    wb.begin_own_turn("side", &live).expect("open the successor turn");
    wb.partial_delta("side", &live, "next", None, "successor draft");

    assert!(
        wb.prepare_turn_stop("side", &live, Some("previous"), &InterruptSource::Person)
            .is_none()
    );
    assert!(
        owner
            .emitted
            .lock()
            .expect("fixture emissions")
            .iter()
            .all(|emit| !matches!(emit, Emit::Delta(_)))
    );
    assert_eq!(
        wb.thread_stream("side", 0).expect("successor snapshot").messages[0].text,
        "successor draft"
    );
    wb.flush_due_replies("side", &live, Instant::now() + IDLE_FLUSH);
    assert!(
        owner
            .emitted
            .lock()
            .expect("fixture emissions")
            .iter()
            .any(|emit| matches!(
                emit, Emit::Delta(delta) if delta.id == "next" && delta.text == "successor draft"
            ))
    );
}
