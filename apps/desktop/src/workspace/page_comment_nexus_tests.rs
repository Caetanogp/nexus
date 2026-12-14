use super::*;

fn send(thread: &str, side: &str, comment: &str, text: &str) -> Step {
    Step::Send {
        thread: thread.into(),
        side: side.into(),
        comment: comment.into(),
        text: text.into(),
    }
}

#[test]
fn the_first_comment_opens_the_side_chat_and_later_ones_go_to_it() {
    let mut threads = NexusThreads::default();
    assert_eq!(
        threads.send("pcm_1", None, "pcm_1".into(), "Wrong logo.".into()),
        Some(Step::Open {
            thread: "pcm_1".into(),
            comment: "pcm_1".into(),
            text: "Wrong logo.".into(),
        })
    );
    // A reply sent while the side chat opens waits.
    assert_eq!(threads.send("pcm_1", None, "pcm_3".into(), "Hey".into()), None);
    assert_eq!(
        threads.opened("pcm_1", "t_side".into(), "pcm_1".into(), "Wrong logo.".into()),
        send("pcm_1", "t_side", "pcm_1", "Wrong logo.")
    );
    assert!(threads.busy("pcm_1"));
    // Answered: the reply goes to the same side chat, as written.
    assert_eq!(threads.done("pcm_1"), Some(send("pcm_1", "t_side", "pcm_3", "Hey")));
    assert_eq!(threads.done("pcm_1"), None);
    assert!(!threads.busy("pcm_1"));
}

#[test]
fn a_thread_with_a_kept_side_chat_reuses_it() {
    let mut threads = NexusThreads::default();
    assert_eq!(
        threads.send("pcm_1", Some("t_side".into()), "pcm_4".into(), "And the title?".into()),
        Some(send("pcm_1", "t_side", "pcm_4", "And the title?"))
    );
}

#[test]
fn threads_do_not_wait_for_each_other() {
    let mut threads = NexusThreads::default();
    threads.send("pcm_1", Some("t_a".into()), "pcm_2".into(), "One".into());
    assert_eq!(
        threads.send("pcm_5", Some("t_b".into()), "pcm_6".into(), "Two".into()),
        Some(send("pcm_5", "t_b", "pcm_6", "Two"))
    );
}

#[test]
fn a_side_chat_that_did_not_open_drops_its_queue_and_tries_again_next_time() {
    let mut threads = NexusThreads::default();
    threads.send("pcm_1", None, "pcm_1".into(), "A".into());
    threads.send("pcm_1", None, "pcm_2".into(), "B".into());
    assert_eq!(threads.not_opened("pcm_1"), vec!["pcm_2".to_string()]);
    assert!(matches!(
        threads.send("pcm_1", None, "pcm_3".into(), "C".into()),
        Some(Step::Open { .. })
    ));
}

#[test]
fn a_message_still_open_after_a_restart_holds_the_next_send() {
    let mut threads = NexusThreads::default();
    threads.working("pcm_1", "t_side".into());
    assert_eq!(threads.send("pcm_1", None, "pcm_9".into(), "Next".into()), None);
    assert_eq!(threads.done("pcm_1"), Some(send("pcm_1", "t_side", "pcm_9", "Next")));
}

#[test]
fn the_page_session_starts_once_for_every_thread_that_needs_it() {
    let mut session = PageSession::default();
    assert_eq!(session.need("pcm_1".into(), "pcm_1".into(), "A".into()), Need::Start);
    assert_eq!(session.need("pcm_5".into(), "pcm_5".into(), "B".into()), Need::Wait);
    assert_eq!(
        session.started("t_page".into()),
        vec![
            ("pcm_1".to_string(), "pcm_1".to_string(), "A".to_string()),
            ("pcm_5".to_string(), "pcm_5".to_string(), "B".to_string()),
        ]
    );
    assert_eq!(
        session.need("pcm_7".into(), "pcm_7".into(), "C".into()),
        Need::Ready("t_page".into())
    );
}

#[test]
fn a_page_session_that_did_not_start_is_tried_again() {
    let mut session = PageSession::default();
    session.need("pcm_1".into(), "pcm_1".into(), "A".into());
    assert_eq!(session.not_started().len(), 1);
    assert_eq!(session.need("pcm_1".into(), "pcm_2".into(), "B".into()), Need::Start);
    let mut kept = PageSession::known(Some("t_page".into()));
    kept.forget();
    assert_eq!(kept.need("pcm_1".into(), "pcm_2".into(), "B".into()), Need::Start);
}
