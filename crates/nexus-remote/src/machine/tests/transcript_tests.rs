use super::*;

#[derive(Debug, PartialEq, Eq)]
enum Seen {
    Durable(i64),
    Boundary(String),
}

#[derive(Default)]
struct Record(Mutex<Vec<Seen>>);

impl Sink for Record {
    fn push(&self, push: &Pushed) {
        let seq = push.payload["seq"].as_i64().expect("durable sequence");
        self.0.lock().expect("trace").push(Seen::Durable(seq));
    }

    fn status(&self, _: &Status) {}

    fn retire_draft(&self, thread: &str, target: DraftTarget<'_>) {
        let DraftTarget::Item { id, parent: None } = target else {
            panic!("expected a lead text boundary");
        };
        assert_eq!(thread, "a");
        self.0.lock().expect("trace").push(Seen::Boundary(id.into()));
    }
}

fn final_text(seq: i64, id: &str) -> Pushed {
    Pushed {
        event: "wb:event".into(),
        payload: json!({
            "threadId": "a", "seq": seq, "at": seq,
            "event": {"kind":"text", "id":id, "text":"Finished", "parent":null}
        }),
    }
}

#[tokio::test]
async fn catch_up_and_reads_deliver_rows_once_and_retire_only_at_live_positions() {
    let sink = Arc::new(Record::default());
    let remote = Remote::start(Arc::new(Nowhere), sink.clone(), Backoff::default());
    let inner = &remote.inner;

    inner.deliver(final_text(1, "first"), Source::Wire);
    inner.deliver(final_text(2, "caught-up"), Source::CatchUp);
    inner.deliver(final_text(2, "caught-up"), Source::Wire);
    inner
        .transcript
        .lock()
        .expect("transcript")
        .read_page("a", Some((3, 4)));
    inner.deliver(final_text(2, "caught-up"), Source::Wire);
    inner.deliver(final_text(3, "page"), Source::Wire);
    inner.transcript.lock().expect("transcript").begin_connection();
    inner.deliver(final_text(4, "old-connection"), Source::Wire);
    inner.deliver(final_text(5, "next"), Source::Wire);

    assert_eq!(
        *sink.0.lock().expect("trace"),
        [
            Seen::Durable(1),
            Seen::Durable(2),
            Seen::Boundary("caught-up".into()),
            Seen::Boundary("page".into()),
            Seen::Durable(5),
        ]
    );
    remote.close();
}

#[test]
fn a_live_row_omitted_from_an_applied_page_still_reaches_the_transcript() {
    let mut transcript = Transcript::default();
    assert!(matches!(transcript.observe("a", 1, Source::Wire), Delivery::Push));
    transcript.read_page("a", Some((4, 5)));
    assert!(matches!(transcript.observe("a", 3, Source::Wire), Delivery::Push));
    assert!(matches!(transcript.observe("a", 4, Source::Wire), Delivery::Retire));
    assert_eq!(transcript.cursors(), [("a".into(), 1)]);
    transcript.begin_connection();
    assert!(matches!(transcript.observe("a", 2, Source::CatchUp), Delivery::Push));
    assert!(matches!(transcript.observe("a", 3, Source::CatchUp), Delivery::Skip));
    assert_eq!(transcript.cursors(), [("a".into(), 5)]);
}

#[test]
fn a_page_applied_after_a_drop_keeps_the_entire_gap_available_for_another_reconnect() {
    let mut transcript = Transcript::default();
    for seq in 1..=10 {
        assert!(matches!(transcript.observe("a", seq, Source::Wire), Delivery::Push));
    }
    transcript.begin_connection();
    transcript.read_page("a", Some((400, 1000)));

    transcript.begin_connection();
    assert_eq!(transcript.cursors(), [("a".into(), 10)]);
    for seq in 11..=1000 {
        let delivery = transcript.observe("a", seq, Source::CatchUp);
        assert!(
            matches!(
                (seq, delivery),
                (11..=399, Delivery::Push) | (400..=1000, Delivery::Skip)
            ),
            "catch-up delivery of row {seq}"
        );
    }
    assert_eq!(transcript.cursors(), [("a".into(), 1000)]);
}

#[test]
fn a_latest_page_keeps_the_tail_of_a_live_gap_available_after_the_socket_drops() {
    let mut transcript = Transcript::default();
    for seq in 1..=140 {
        assert!(matches!(transcript.observe("a", seq, Source::Wire), Delivery::Push));
    }
    transcript.read_page("a", Some((151, 250)));
    for seq in 141..=145 {
        assert!(matches!(transcript.observe("a", seq, Source::Wire), Delivery::Push));
    }

    transcript.begin_connection();
    assert_eq!(transcript.cursors(), [("a".into(), 145)]);
    for seq in 146..=250 {
        let delivery = transcript.observe("a", seq, Source::CatchUp);
        assert!(
            matches!(
                (seq, delivery),
                (146..=150, Delivery::Push) | (151..=250, Delivery::Skip)
            ),
            "catch-up delivery of row {seq}"
        );
    }
    assert_eq!(transcript.cursors(), [("a".into(), 250)]);
}

#[test]
fn an_initial_history_page_sets_the_start_of_catch_up() {
    let mut transcript = Transcript::default();
    transcript.read_page("a", Some((400, 1000)));
    assert_eq!(transcript.cursors(), [("a".into(), 1000)]);
    // A queued row older than the first page still belongs to the live connection.
    assert!(matches!(transcript.observe("a", 399, Source::Wire), Delivery::Push));
    assert!(matches!(transcript.observe("a", 400, Source::Wire), Delivery::Retire));

    transcript.begin_connection();
    assert!(matches!(transcript.observe("a", 1000, Source::CatchUp), Delivery::Skip));
    assert!(matches!(transcript.observe("a", 1001, Source::CatchUp), Delivery::Push));
    assert_eq!(transcript.cursors(), [("a".into(), 1001)]);
}

#[test]
fn an_older_page_tracks_its_rows_without_extending_the_initial_window() {
    let mut transcript = Transcript::default();
    transcript.read_page("a", Some((26, 29)));
    transcript.read_page("a", Some((12, 18)));
    assert!(matches!(transcript.observe("a", 14, Source::Wire), Delivery::Retire));
    assert!(matches!(transcript.observe("a", 19, Source::Wire), Delivery::Push));
    assert_eq!(transcript.cursors(), [("a".into(), 29)]);
}

#[test]
fn the_first_wire_row_sets_the_history_window_without_a_page() {
    let mut transcript = Transcript::default();
    assert!(!transcript.holds("unpaged"));
    assert!(matches!(
        transcript.observe("unpaged", 500, Source::Wire),
        Delivery::Push
    ));
    transcript.begin_connection();
    assert_eq!(transcript.cursors(), [("unpaged".into(), 500)]);
    assert!(matches!(
        transcript.observe("unpaged", 500, Source::CatchUp),
        Delivery::Skip
    ));
    assert!(matches!(
        transcript.observe("unpaged", 501, Source::CatchUp),
        Delivery::Push
    ));
}
