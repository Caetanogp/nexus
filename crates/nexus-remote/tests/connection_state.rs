//! Checks the reconnect model in `machine::connection_state` by exhaustive search.
//!
//! The search starts from a new automatic remote and a new manual one. It applies every event to every state it
//! reaches, until no new state appears. The state space is finite, so each test below checks its property in every
//! reachable state, not in a sample. A failure prints the shortest path from a new remote to the bad state.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet, VecDeque};

use nexus_remote::machine::connection_state::{Event, MAX_STEP, Mode, Phase, State, next};

/// Every event, with both values of each flag. Add a new `Event` variant here, or the search does not try it.
const EVENTS: [Event; 15] = [
    Event::Connected,
    Event::Failed { heals: true },
    Event::Failed { heals: false },
    Event::OtherProtocol,
    Event::Dropped { lasted: true },
    Event::Dropped { lasted: false },
    Event::Replaced,
    Event::WaitOver,
    Event::TryAgain,
    Event::ViewRetry,
    Event::Hold,
    Event::Resume,
    Event::UpdateStarted,
    Event::UpdateEnded,
    Event::Close,
];

/// The reachable states in search order, and how the search first reached each one (`None` for a new remote).
struct Reachable {
    states: Vec<State>,
    from: HashMap<State, Option<(State, Event)>>,
}

/// Searches every state that a new remote can reach. The step must stay at or below `MAX_STEP`: this keeps the space
/// finite, so the search ends.
fn reachable() -> Reachable {
    let mut found = Reachable {
        states: Vec::new(),
        from: HashMap::new(),
    };
    let mut queue = VecDeque::new();
    for mode in [Mode::Automatic, Mode::Manual] {
        let start = State::start(mode);
        found.from.insert(start, None);
        queue.push_back(start);
    }
    while let Some(state) = queue.pop_front() {
        assert!(
            state.step <= MAX_STEP,
            "The step passes MAX_STEP.\n{}",
            found.path(state)
        );
        found.states.push(state);
        for event in EVENTS {
            let after = next(state, event);
            if let Entry::Vacant(slot) = found.from.entry(after) {
                slot.insert(Some((state, event)));
                queue.push_back(after);
            }
        }
    }
    println!("{} reachable states", found.states.len());
    found
}

impl Reachable {
    /// The shortest path from a new remote to `state`, one line per step.
    fn path(&self, state: State) -> String {
        let mut lines = vec![format!("{state:?}")];
        let mut at = state;
        while let Some(Some((before, event))) = self.from.get(&at) {
            lines.push(format!("{before:?} --{event:?}-->"));
            at = *before;
        }
        lines.reverse();
        lines.join("\n")
    }

    /// Checks `holds` on every transition from every reachable state.
    fn check_each_transition(&self, property: &str, holds: impl Fn(State, Event, State) -> bool) {
        for &state in &self.states {
            for event in EVENTS {
                let after = next(state, event);
                assert!(
                    holds(state, event, after),
                    "{property}\n{}\n--{event:?}--> {after:?}",
                    self.path(state)
                );
            }
        }
    }

    /// Checks `holds` on every reachable state.
    fn check_each_state(&self, property: &str, holds: impl Fn(State) -> bool) {
        for &state in &self.states {
            assert!(holds(state), "{property}\n{}", self.path(state));
        }
    }
}

/// P1. Only the `Connected` result enters `Connected`. Every event that ends the connection leaves it.
#[test]
fn only_the_connected_result_enters_connected_and_every_drop_leaves_it() {
    reachable().check_each_transition(
        "P1: Connected without a Connected result, or Connected after the connection ended.",
        |before, event, after| {
            let enters = before.phase != Phase::Connected && after.phase == Phase::Connected;
            let ends = matches!(event, Event::Dropped { .. } | Event::Replaced);
            let stays = before.phase == Phase::Connected && after.phase == Phase::Connected;
            !(enters && event != Event::Connected) && !(ends && stays)
        },
    );
}

/// P2. A failed try never leads straight to another try.
#[test]
fn a_failed_try_never_leads_straight_to_another_try() {
    reachable().check_each_transition("P2: a failed try leads straight to another try.", |_, event, after| {
        !(matches!(event, Event::Failed { .. }) && after.phase == Phase::Connecting)
    });
}

/// P3. `Hold` enters `Held` from every phase but `Closed`. While held, only `Resume` or `Close` change the phase.
#[test]
fn hold_enters_held_and_only_resume_or_close_leave_it() {
    reachable().check_each_transition(
        "P3: Hold does not enter Held, or an event other than Resume or Close leaves Held.",
        |before, event, after| {
            let hold_misses = before.phase != Phase::Closed && event == Event::Hold && after.phase != Phase::Held;
            let held_leaves = before.phase == Phase::Held
                && !matches!(event, Event::Resume | Event::Close)
                && after.phase != Phase::Held;
            !hold_misses && !held_leaves
        },
    );
}

/// P4. `Close` enters `Closed` from every phase. `Closed` is final.
#[test]
fn close_enters_closed_and_closed_is_final() {
    reachable().check_each_transition(
        "P4: Close does not enter Closed, or an event leaves Closed.",
        |before, event, after| {
            let close_misses = event == Event::Close && after.phase != Phase::Closed;
            let closed_changes = before.phase == Phase::Closed && after != before;
            !close_misses && !closed_changes
        },
    );
}

/// P5. From every reachable state but `Closed`, a path leads to `Connected`.
#[test]
fn every_state_but_closed_has_a_path_to_connected() {
    reachable().check_each_state("P5: no path leads to Connected.", |state| {
        state.phase == Phase::Closed || leads_to_connected(state)
    });
}

/// Whether some sequence of events takes `state` to `Connected`.
fn leads_to_connected(state: State) -> bool {
    let mut seen = HashSet::from([state]);
    let mut queue = VecDeque::from([state]);
    while let Some(at) = queue.pop_front() {
        if at.phase == Phase::Connected {
            return true;
        }
        for event in EVENTS {
            let after = next(at, event);
            if seen.insert(after) {
                queue.push_back(after);
            }
        }
    }
    false
}

/// P6. A manual remote never reaches `Waiting`. An automatic one never reaches `AskRetry`.
#[test]
fn a_manual_remote_never_waits_and_an_automatic_one_never_asks() {
    reachable().check_each_state("P6: a remote reaches the other mode's phase.", |state| {
        match state.mode {
            Mode::Manual => state.phase != Phase::Waiting,
            Mode::Automatic => state.phase != Phase::AskRetry,
        }
    });
}

/// P7. A connection that ends before `Backoff::healthy` never leads straight to another try.
/// The drop comes only from `Connected`: in another phase, the loop has no connection to drop.
/// Without this rule, a host that drops at once makes the loop try again without a wait.
#[test]
fn an_early_drop_never_leads_straight_to_another_try() {
    reachable().check_each_transition(
        "P7: an early drop leads straight to another try.",
        |before, event, after| {
            !(before.phase == Phase::Connected
                && event == Event::Dropped { lasted: false }
                && after.phase == Phase::Connecting)
        },
    );
}
