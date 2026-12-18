//! Why a loaded session stays loaded, and when the idle stop ([`Workbench::reap_idle`]) ends it. One rule serves
//! both: the reaper stops a session whose hold says it stops now, and the Resources page reads the same hold for its
//! "keeps 2 commands", "waits for a wake-up" and "stops in 12 min" (`wb_idle_holds`).

use std::collections::HashMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{BACKGROUND_IDLE_FACTOR, Workbench};

/// What one live session's state says, read under its lock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    /// The machine's lease holds it for a turn: one that starts, runs or waits for an approval, a message lined up,
    /// or a steered notice ([`crate::lease::Work::is_turn`]).
    pub busy: bool,
    /// A wake-up the agent set may still come.
    pub waking: bool,
    /// Background tasks the agent left running.
    pub background: usize,
    /// Linked sessions at work, or results it has not read.
    pub crew: bool,
    /// A watched terminal command still runs.
    pub watched: bool,
    /// Nothing was heard from it for this long.
    pub quiet: Duration,
}

/// Why a live session stays loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Hold {
    /// A turn runs or a message waits: it never stops for idling.
    Working,
    /// A wake-up the agent set keeps it until the wake-up's grace ends.
    Waking,
    /// A watched command keeps it while the command runs (`stops_in_ms` is `None`). Background tasks or linked sessions
    /// keep it at most [`BACKGROUND_IDLE_FACTOR`] times the idle time.
    #[serde(rename_all = "camelCase")]
    Keeps {
        /// Background tasks the agent left running.
        commands: usize,
        /// Linked sessions at work, or results it has not read.
        crew: bool,
        /// A watched terminal command runs.
        watched: bool,
        /// Until the idle stop ends it. `None` while a watched command runs: no time bounds it.
        stops_in_ms: Option<u64>,
    },
    /// Nothing keeps it: it stops after the idle time.
    #[serde(rename_all = "camelCase")]
    Idle { stops_in_ms: u64 },
}

impl Hold {
    /// The idle stop ends the session now.
    pub fn stops_now(self) -> bool {
        matches!(
            self,
            Hold::Keeps {
                stops_in_ms: Some(0),
                ..
            } | Hold::Idle { stops_in_ms: 0 }
        )
    }
}

/// The hold of a session with `facts`, when the idle time is `idle_after`.
pub fn hold(facts: Facts, idle_after: Duration) -> Hold {
    if facts.busy {
        return Hold::Working;
    }
    // A wake-up the agent set lives in its process: stopping it would cancel the wake-up.
    if facts.waking {
        return Hold::Waking;
    }
    // A watched command keeps it while it runs: Nexus's own record says it runs, and its exit notice reaches only a
    // running agent. Work left in the background gets the background-work time: a task whose end was never reported
    // must not hold a process forever. So do linked sessions: a stopped parent starts again for their results.
    let left = |after: Duration| after.saturating_sub(facts.quiet).as_millis() as u64;
    if facts.background > 0 || facts.crew || facts.watched {
        Hold::Keeps {
            commands: facts.background,
            crew: facts.crew,
            watched: facts.watched,
            stops_in_ms: (!facts.watched).then(|| left(idle_after * BACKGROUND_IDLE_FACTOR)),
        }
    } else {
        Hold::Idle {
            stops_in_ms: left(idle_after),
        }
    }
}

impl Workbench {
    /// The hold of each live session, by session id.
    pub fn idle_holds(&self) -> HashMap<String, Hold> {
        let idle_after = self.config().idle_after;
        let lease = self.lease();
        self.all_live()
            .into_iter()
            .map(|(id, live)| {
                let facts = self.facts(&id, &live, &lease);
                (id, hold(facts, idle_after))
            })
            .collect()
    }

    /// What the machine's lease and `live`'s state say now. The lease decides whether a turn, a wake-up or a watched
    /// command holds the session, as it decides for the machine. Crew is asked after the state's lock is let go.
    pub(crate) fn facts(&self, id: &str, live: &crate::Live, lease: &crate::lease::Lease) -> Facts {
        use crate::lease::Work;
        let mut facts = {
            let state = live.state();
            Facts {
                busy: lease.holds(id, Work::is_turn),
                waking: lease.holds(id, |work| work == Work::Wakeup),
                background: state.background.len(),
                quiet: state.last_activity.elapsed(),
                ..Facts::default()
            }
        };
        if !facts.busy && !facts.waking {
            facts.crew = self.holds_crew(id);
            facts.watched = lease.holds(id, |work| work == Work::Watch);
        }
        facts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDLE: Duration = Duration::from_secs(30 * 60);
    const MIN: Duration = Duration::from_secs(60);

    fn quiet(quiet: Duration) -> Facts {
        Facts {
            quiet,
            ..Facts::default()
        }
    }

    #[test]
    fn an_idle_session_stops_after_the_idle_time() {
        assert_eq!(
            hold(quiet(10 * MIN), IDLE),
            Hold::Idle {
                stops_in_ms: 20 * 60_000
            }
        );
        assert!(!hold(quiet(10 * MIN), IDLE).stops_now());
        assert!(hold(quiet(IDLE), IDLE).stops_now());
        assert!(hold(quiet(2 * IDLE), IDLE).stops_now());
    }

    #[test]
    fn a_turn_or_a_wake_up_keeps_it_however_long_it_is_quiet() {
        let busy = Facts {
            busy: true,
            ..quiet(100 * IDLE)
        };
        assert_eq!(hold(busy, IDLE), Hold::Working);
        let waking = Facts {
            waking: true,
            background: 2,
            ..quiet(100 * IDLE)
        };
        assert_eq!(hold(waking, IDLE), Hold::Waking);
        assert!(!hold(waking, IDLE).stops_now());
    }

    #[test]
    fn a_watched_command_keeps_it_however_long_it_is_quiet() {
        for facts in [
            Facts {
                watched: true,
                ..quiet(100 * IDLE)
            },
            Facts {
                watched: true,
                background: 1,
                crew: true,
                ..quiet(100 * IDLE)
            },
        ] {
            let held = hold(facts, IDLE);
            assert!(!held.stops_now(), "{facts:?}");
            assert!(matches!(held, Hold::Keeps { stops_in_ms: None, .. }), "{held:?}");
        }
    }

    #[test]
    fn background_work_or_crew_keep_it_for_the_longer_time() {
        for facts in [
            Facts {
                background: 2,
                ..quiet(IDLE)
            },
            Facts {
                crew: true,
                ..quiet(IDLE)
            },
        ] {
            let held = hold(facts, IDLE);
            assert!(!held.stops_now(), "{facts:?}");
            assert!(matches!(held, Hold::Keeps { stops_in_ms: Some(ms), .. } if ms == 11 * 30 * 60_000));
            assert!(
                hold(
                    Facts {
                        quiet: 12 * IDLE,
                        ..facts
                    },
                    IDLE
                )
                .stops_now()
            );
        }
        assert!(matches!(
            hold(
                Facts {
                    background: 2,
                    ..quiet(MIN)
                },
                IDLE
            ),
            Hold::Keeps {
                commands: 2,
                crew: false,
                watched: false,
                ..
            }
        ));
    }

    #[test]
    fn a_hold_goes_over_the_wire_by_kind() {
        let held = Hold::Keeps {
            commands: 1,
            crew: false,
            watched: false,
            stops_in_ms: Some(5),
        };
        assert_eq!(
            serde_json::to_value(held).expect("test setup"),
            serde_json::json!({ "kind": "keeps", "commands": 1, "crew": false, "watched": false, "stopsInMs": 5 })
        );
        // No time bounds a watched hold: null, not a number a JS reader rounds.
        let watched = Hold::Keeps {
            commands: 0,
            crew: false,
            watched: true,
            stops_in_ms: None,
        };
        assert_eq!(
            serde_json::to_value(watched).expect("test setup"),
            serde_json::json!({ "kind": "keeps", "commands": 0, "crew": false, "watched": true, "stopsInMs": null })
        );
    }
}
