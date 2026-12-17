use super::*;
use crate::driver::{Out, Protocol};
use crate::event::Usage;
use crate::store::Store;
use crate::test_live::test_live;
use crate::{Config, Emit, Host, Input, Launch, LaunchRequest, ProcessEnd, Result};
use futures::future::BoxFuture;
use std::time::Instant;
use tokio::sync::{mpsc, watch};

struct NoopHost;

impl Host for NoopHost {
    fn launch(&self, _: LaunchRequest) -> BoxFuture<'static, Result<Launch>> {
        Box::pin(async { panic!("interrupt tests never launch") })
    }

    fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        Box::pin(async { true })
    }

    fn price(&self, _: &str, _: &Usage) -> Option<f64> {
        None
    }

    fn emit(&self, _: Emit) {}
}

struct RecordingProtocol;

impl Protocol for RecordingProtocol {
    fn open(&mut self) -> Vec<Out> {
        vec![]
    }

    fn say_with_seq(&mut self, say: Say, _seq: Option<i64>) -> Vec<Out> {
        vec![Out::Reply(match say {
            Say::User { text, .. } | Say::Steer { text, .. } => text,
            Say::Compact { .. } => "compact".into(),
            Say::Interrupt { .. } => "interrupt".into(),
            _ => panic!("unexpected command"),
        })]
    }

    fn read(&mut self, _: &str) -> Vec<Out> {
        vec![]
    }
}

fn turn(phase: TurnPhase) -> Turn {
    Turn {
        id: "turn_before".into(),
        phase,
        started: Instant::now(),
        stopping: false,
        held: None,
        editing: false,
        seq: None,
        person_input: false,
        person: false,
        setup_authority: None,
        notice: false,
        watch_turn: false,
        spontaneous: false,
        parked_for_notice: false,
    }
}

fn fixture(phase: TurnPhase) -> (Workbench, Arc<Live>, mpsc::UnboundedReceiver<Input>) {
    let wb = Workbench::new(
        Store::in_memory().expect("store"),
        Arc::new(NoopHost),
        Config::default(),
    )
    .expect("workbench");
    let (live, input) = test_live(RecordingProtocol);
    {
        let mut state = live.state();
        state.spawned = true;
        let mut front = turn(phase);
        front.seq = Some(2);
        state.turns.push_back(front);
    }
    wb.inner
        .live
        .lock()
        .expect("live registry")
        .insert("child".into(), live.clone());
    (wb, live, input)
}

fn line_up_prompt(live: &Live) {
    live.state().line_up(
        Some(2),
        Say::User {
            text: "prompt".into(),
            images: vec![],
        },
    );
}

#[test]
fn lined_up_input_keeps_its_sequence_through_title_decoration() {
    struct RecordInput(mpsc::UnboundedSender<(Say, Option<i64>)>);

    impl Protocol for RecordInput {
        fn open(&mut self) -> Vec<Out> {
            vec![]
        }

        fn say_with_seq(&mut self, say: Say, seq: Option<i64>) -> Vec<Out> {
            self.0.send((say, seq)).expect("record adapter input");
            vec![]
        }

        fn read(&mut self, _: &str) -> Vec<Out> {
            vec![]
        }
    }

    for (prompt, asks_for_title) in [("prompt", true), ("/help", false)] {
        let (wb, live, _input) = fixture(TurnPhase::Waiting);
        let (tx, mut received) = mpsc::unbounded_channel();
        *live.protocol() = crate::title::wrap(Box::new(RecordInput(tx)), "test");
        live.state().line_up(
            Some(2),
            Say::User {
                text: prompt.into(),
                images: vec![],
            },
        );
        wb.send_lined_up("child", &live).expect("send lined-up prompt");
        let (Say::User { text, .. }, seq) = received.try_recv().expect("adapter received the prompt") else {
            panic!("expected the user prompt");
        };
        assert_eq!(seq, Some(2), "{prompt}");
        assert_eq!(text.contains("[nexus-title:test]"), asks_for_title);
        assert_eq!(text.lines().next(), Some(prompt));
    }
}

#[test]
fn an_interrupt_can_only_target_the_current_linked_turn() {
    for phase in [TurnPhase::Active, TurnPhase::Waiting] {
        let mut turn = turn(phase);
        assert!(can_interrupt(&turn, None));
        assert!(can_interrupt(&turn, Some("turn_before")));
        assert!(!can_interrupt(&turn, Some("turn_after")));
        turn.person = true;
        assert!(!can_interrupt(&turn, Some("turn_before")));
    }
    for phase in [TurnPhase::InterruptRequested, TurnPhase::ResultReady] {
        assert!(!can_interrupt(&turn(phase), Some("turn_before")));
    }
}

#[test]
fn a_next_turn_reservation_requires_interrupt_timing_and_a_busy_delivery() {
    for delivery in [
        ChildDelivery::Steer("turn".into()),
        ChildDelivery::Queue,
        ChildDelivery::Unavailable,
    ] {
        assert!(next_turn(MessageTiming::Interrupt, &delivery));
        assert!(!next_turn(MessageTiming::Normal, &delivery));
    }
    assert!(!next_turn(MessageTiming::Interrupt, &ChildDelivery::Idle));
    assert!(!next_turn(MessageTiming::Normal, &ChildDelivery::Idle));
}

#[test]
fn a_result_after_capture_prevents_the_interrupt() {
    let (wb, live, mut input) = fixture(TurnPhase::Active);
    let target = ChildTurn::capture(live.clone()).expect("capture active turn");
    live.mark_result(&[Out::Result {
        total_cost_usd: None,
        duration_ms: 0,
        error: None,
        interrupted: false,
        context_window: None,
    }]);
    assert!(!target.interrupt(&wb, "child"));
    assert!(matches!(input.try_recv(), Err(mpsc::error::TryRecvError::Empty)));
    assert!(live.state().interrupt_after_release.is_none());
}

#[test]
fn a_person_stop_does_not_cancel_a_replacement_turn() {
    let (_, live, mut input) = fixture(TurnPhase::Active);
    let stopped = live.state().turns.front().expect("current turn").id.clone();
    {
        let mut state = live.state();
        state.turns.pop_front();
        let mut replacement = turn(TurnPhase::Active);
        replacement.id = "turn_after".into();
        replacement.person = true;
        state.turns.push_back(replacement);
    }

    InterruptSource::Person.interrupt(&live, &stopped);
    assert!(matches!(input.try_recv(), Err(mpsc::error::TryRecvError::Empty)));
    InterruptSource::Person.interrupt(&live, "turn_after");
    assert!(matches!(input.try_recv(), Ok(Input::Line(line)) if line == "interrupt"));
}

#[tokio::test]
async fn a_checkpoint_held_prompt_goes_out_before_its_interrupt() {
    let (wb, live, mut input) = fixture(TurnPhase::Waiting);
    let (written, checkpoint) = watch::channel(false);
    {
        let mut state = live.state();
        state.checkpoint = Some(checkpoint);
        state.releasing = true;
    }
    line_up_prompt(&live);
    let target = ChildTurn::capture(live.clone()).expect("capture waiting turn");
    assert!(target.interrupt(&wb, "child"));
    assert!(matches!(input.try_recv(), Err(mpsc::error::TryRecvError::Empty)));
    // The prior prompt's sender can reach its release check after this turn takes the front.
    interrupt_released(&wb, "child", &live, "turn_before");
    assert!(matches!(input.try_recv(), Err(mpsc::error::TryRecvError::Empty)));
    {
        let state = live.state();
        let deferred = state.interrupt_after_release.as_ref().expect("armed interrupt");
        assert!(deferred.applies_to(state.turns.front().expect("front turn")));
        assert!(state.blocks_linked_steer());
    }
    wb.send_lined_up("child", &live).expect("wait for checkpoint");
    assert!(matches!(input.try_recv(), Err(mpsc::error::TryRecvError::Empty)));
    written.send(true).expect("finish checkpoint");
    for expected in ["prompt", "interrupt"] {
        let line = tokio::time::timeout(std::time::Duration::from_secs(1), input.recv())
            .await
            .expect("command sent");
        assert!(matches!(line, Some(Input::Line(line)) if line == expected));
    }
}

#[tokio::test]
async fn a_deferred_halt_replaces_a_child_interrupt_and_blocks_steering() {
    let (wb, live, _) = fixture(TurnPhase::Waiting);
    let target = ChildTurn::capture(live.clone()).expect("capture waiting turn");
    assert!(target.interrupt(&wb, "child"));

    wb.stop_turn("child", InterruptSource::Halt).expect("halt turn");
    let state = live.state();
    assert!(matches!(
        state.interrupt_after_release.as_ref().map(|deferred| &deferred.source),
        Some(InterruptSource::Halt)
    ));
    assert!(state.blocks_linked_steer());
}

#[tokio::test]
async fn a_deferred_person_stop_replaces_a_child_interrupt() {
    let (wb, live, mut input) = fixture(TurnPhase::Waiting);
    let target = ChildTurn::capture(live.clone()).expect("capture waiting turn");
    assert!(target.interrupt(&wb, "child"));

    wb.stop_turn("child", InterruptSource::Person).expect("stop turn");
    let state = live.state();
    assert!(matches!(
        state.interrupt_after_release.as_ref().map(|deferred| &deferred.source),
        Some(InterruptSource::Person)
    ));
    assert!(state.blocks_linked_steer());
    assert!(matches!(input.try_recv(), Err(mpsc::error::TryRecvError::Empty)));
}

#[tokio::test]
async fn a_child_cannot_arm_an_interrupt_after_the_person() {
    let (wb, live, mut input) = fixture(TurnPhase::Waiting);
    wb.stop_turn("child", InterruptSource::Person).expect("stop turn");

    let target = ChildTurn::capture(live.clone()).expect("capture waiting turn");
    assert!(!target.interrupt(&wb, "child"));
    assert!(matches!(input.try_recv(), Err(mpsc::error::TryRecvError::Empty)));
    assert!(matches!(
        live.state()
            .interrupt_after_release
            .as_ref()
            .map(|deferred| &deferred.source),
        Some(InterruptSource::Person)
    ));
}

#[tokio::test]
async fn deferred_stops_refuse_linked_steers_until_the_prompt_is_sent() {
    for source in [
        InterruptSource::Person,
        InterruptSource::Halt,
        InterruptSource::Spend("turn_before".into()),
    ] {
        let (wb, live, mut input) = fixture(TurnPhase::Waiting);
        line_up_prompt(&live);
        wb.stop_turn("child", source).expect("stop turn");

        assert!(matches!(
            wb.busy_state("child"),
            Ok(super::super::steer::BusyState::Unavailable)
        ));
        assert_eq!(
            wb.steer_notice("child", "Later notice").expect_err("refuse notice"),
            "The agent is stopping, so the notice can't reach it."
        );
        assert!(matches!(input.try_recv(), Err(mpsc::error::TryRecvError::Empty)));
    }
}

#[tokio::test]
async fn a_deferred_interrupt_waits_for_its_prompt_after_an_older_steer() {
    for seq in [Some(2), None] {
        for source in [InterruptSource::Child, InterruptSource::Person] {
            let (wb, live, mut input) = fixture(TurnPhase::Waiting);
            live.state().turns.front_mut().expect("front turn").seq = seq;
            live.state().line_up(
                Some(1),
                Say::Steer {
                    text: "older steer".into(),
                    images: vec![],
                    person: false,
                    setup_authority: None,
                },
            );
            let prompt = if seq.is_none() {
                live.state().line_up(
                    None,
                    Say::Compact {
                        request: "compact".into(),
                        instructions: None,
                    },
                );
                "compact"
            } else {
                line_up_prompt(&live);
                "prompt"
            };
            if matches!(source, InterruptSource::Child) {
                let target = ChildTurn::capture(live.clone()).expect("capture waiting turn");
                assert!(target.interrupt(&wb, "child"));
            } else {
                wb.stop_turn("child", source).expect("stop turn");
            }

            wb.send_lined_up("child", &live).expect("send lined-up messages");
            for expected in ["older steer", prompt, "interrupt"] {
                assert!(matches!(input.try_recv(), Ok(Input::Line(line)) if line == expected));
            }
            assert!(matches!(input.try_recv(), Err(mpsc::error::TryRecvError::Empty)));
            assert!(live.state().interrupt_after_release.is_none());
        }
    }
}

#[test]
fn a_run_that_stops_before_release_gets_neither_prompt_nor_child_interrupt() {
    let (wb, live, mut input) = fixture(TurnPhase::Waiting);
    line_up_prompt(&live);
    let target = ChildTurn::capture(live.clone()).expect("capture waiting turn");
    assert!(target.interrupt(&wb, "child"));
    live.state().stop = Some(crate::StopReason::Stop);

    wb.send_lined_up("child", &live).expect("skip release");
    assert!(matches!(input.try_recv(), Err(mpsc::error::TryRecvError::Empty)));
    let state = live.state();
    assert_eq!(state.unsent.len(), 1, "the unread prompt remains for finish");
    assert!(state.interrupt_after_release.is_none());
}

#[test]
fn a_spend_notice_waits_for_a_deferred_steer_and_prefixes_only_one_prompt() {
    let (wb, live, mut input) = fixture(TurnPhase::Active);
    {
        let mut state = live.state();
        state.spend_notice_pending = true;
        state.line_up(
            Some(3),
            Say::Steer {
                text: "first prompt".into(),
                images: vec![],
                person: true,
                setup_authority: Some("desktop".into()),
            },
        );
        state.turns.front_mut().expect("current turn").phase = TurnPhase::ResultReady;
    }
    wb.send_lined_up("child", &live).expect("defer the late steer");
    assert!(matches!(input.try_recv(), Err(mpsc::error::TryRecvError::Empty)));
    {
        let mut state = live.state();
        assert!(state.spend_notice_pending, "a deferred steer has not used the notice");
        state.turns.pop_front();
        let next = state.turns.front_mut().expect("deferred turn");
        assert_eq!(
            next.setup_authority.as_ref().map(|authority| authority.as_str()),
            Some("desktop")
        );
        let seq = next.seq;
        let prompt = next.held.take().expect("deferred prompt");
        state.line_up(seq, prompt);
    }
    wb.send_lined_up("child", &live).expect("release the deferred prompt");
    assert!(matches!(input.try_recv(), Ok(Input::Line(line))
        if line == format!("{}\n\nfirst prompt", crate::linked::spend::STOP_NOTICE)));

    {
        let mut state = live.state();
        state.turns.pop_front();
        let mut next = turn(TurnPhase::Waiting);
        next.seq = Some(4);
        state.turns.push_back(next);
        state.line_up(
            Some(4),
            Say::User {
                text: "second prompt".into(),
                images: vec![],
            },
        );
    }
    wb.send_lined_up("child", &live).expect("send the next ordinary prompt");
    assert!(matches!(input.try_recv(), Ok(Input::Line(line)) if line == "second prompt"));
    assert!(!live.state().spend_notice_pending);
}

#[test]
fn a_late_steer_receipt_cannot_restore_a_known_turn_order() {
    let mut steers = crate::UnreservedSteers::default();
    steers.sent(Some(3), "first");
    steers.taken(&[], &[(3, false)]);
    steers.ended_turn();
    assert!(!steers.crossed_result);

    steers.sent(Some(4), "second");
    steers.ended_turn();
    assert!(steers.crossed_result);
    steers.taken(&[], &[(4, false)]);
    steers.ended_turn();
    assert!(steers.crossed_result);
}

#[test]
fn a_person_receipt_cannot_acknowledge_a_notice_with_the_same_text() {
    let mut steers = crate::UnreservedSteers::default();
    steers.sent(None, "same");
    steers.sent(Some(3), "same");
    steers.taken(&["same".into()], &[(3, false)]);
    steers.ended_turn();
    assert!(steers.crossed_result);
}
