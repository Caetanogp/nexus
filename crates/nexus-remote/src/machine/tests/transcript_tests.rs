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
    assert_eq!(transcript.cursors(), [("a".into(), 5)]);
}
