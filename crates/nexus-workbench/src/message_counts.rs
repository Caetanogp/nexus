//! Counts of the messages a session sends and receives, per UTC day, for the organization's usage page.
//!
//! Only numbers are kept: never a message's text, a title or a path. The counts come from what the workbench already
//! stores: the session's event log (`User` and `TurnEnd` rows and the `Session` rows that name the Gateway session),
//! the inbox rows the session sent, the reports it queued for its parent, and the local sessions it started. Nothing
//! here reads a message's text.
//!
//! A [`Counts`] is saved per thread (`store/message_counts.rs`) with the cursors it has read up to, so an app restart
//! neither resets the counts nor counts a row twice. The folds are plain functions of rows, with unit tests.
//!
//! What is measured, and what is not:
//!
//! - `personToAgent`: a `User` row that no other session wrote and no inbox message carries. The workbench cannot tell
//!   the person's own typing from something that sends for them (a script's `nexus sessions send`, the phone, a
//!   bot), so those are in this count too. `fromOutside` is therefore **not sent**.
//! - `agentToPerson`: a `TurnEnd` of a turn that such a `User` row started.
//! - `toSubsessions`, `toParent`, `toOtherSessions`: messages this session sent (inbox rows, a child's explicit
//!   reports to its parent, and a started child's start prompt). The receiver counts nothing for them.
//! - `subsessionsStarted`: local sessions this session's agent started (`spawned_by` is `agent`).
//!
//! A child that Gateway starts or messages (a cloud session, or a queued local one) is not a thread with this session
//! as its parent here, and has no inbox row: Gateway counts it, and this module counts none.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::event::{InboxRelation, StoredEvent, WbEvent};

/// The most days one upload holds. The newest are kept.
pub const MAX_DAYS: usize = 60;
/// How often a running session sends its counts at most.
pub const EVERY: Duration = Duration::from_secs(60);
/// How long the send at a session's end may take. The agent has already stopped.
pub const FINAL_WAIT: Duration = Duration::from_secs(3);

/// What a host's send of one session's counts came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CountsUpload {
    /// Gateway took them.
    Sent,
    /// This Gateway has no such route (404 or 405): not shown, not tried again for this session.
    NotSupported,
    /// Not sent: the host does not send, its usage-data setting is off, or nobody is signed in.
    Skipped,
    /// A network or server failure. The next send is the retry.
    Failed,
}

/// The messages of one UTC day.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Day {
    pub person_to_agent: u64,
    pub agent_to_person: u64,
    pub to_subsessions: u64,
    pub to_parent: u64,
    pub to_other_sessions: u64,
    pub subsessions_started: u64,
}

/// One Gateway session's days, and the time of the newest event they count.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub days: BTreeMap<String, Day>,
    pub as_of: i64,
}

/// The counts of one thread, by the Gateway session each message belongs to, and what has been read so far.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Counts {
    /// The last event number read.
    pub seq: i64,
    /// The last inbox row this session sent that was read.
    pub inbox: i64,
    /// The last report this session queued that was read.
    pub reports: i64,
    /// The local children already counted.
    pub children: BTreeSet<String>,
    /// The Gateway session the latest `Session` row names.
    pub current: Option<String>,
    /// Times of the person's messages that no turn end or `Session` row has placed yet.
    pub pending: Vec<i64>,
    /// A person's message started the turn that is open.
    pub person_turn: bool,
    pub sessions: BTreeMap<String, Session>,
}

/// An inbox row this session sent: its id, when it was made, and who the sender is to the recipient.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sent {
    pub id: i64,
    pub at: i64,
    pub relation: InboxRelation,
}

/// The UTC day (`YYYY-MM-DD`) of a time in milliseconds since 1970.
pub fn day_of(at_ms: i64) -> String {
    let days = at_ms.div_euclid(86_400_000);
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02}")
}

impl Counts {
    fn add(&mut self, session: &str, at: i64, count: impl FnOnce(&mut Day)) {
        let entry = self.sessions.entry(session.to_string()).or_default();
        count(entry.days.entry(day_of(at)).or_default());
        entry.as_of = entry.as_of.max(at);
    }

    /// Places the person's messages that waited for a Gateway session on the current one, if there is one.
    fn place_pending(&mut self) {
        let Some(session) = self.current.clone() else {
            return;
        };
        for at in std::mem::take(&mut self.pending) {
            self.add(&session, at, |day| day.person_to_agent += 1);
        }
    }

    /// Reads the events after [`Counts::seq`]. A message is placed on the session that ran its turn: the one a
    /// `Session` row names between the message and the turn's end, else the one that was current.
    pub fn fold_events(&mut self, events: &[StoredEvent]) {
        let after = self.seq;
        for stored in events.iter().filter(|stored| stored.seq > after) {
            self.seq = stored.seq;
            match &stored.event {
                WbEvent::Session {
                    nexus_session_id: Some(id),
                    ..
                } => {
                    self.current = Some(id.clone());
                    self.place_pending();
                }
                WbEvent::User { from, inbox_ids, .. } if from.is_none() && inbox_ids.is_empty() => {
                    self.pending.push(stored.at);
                    self.person_turn = true;
                }
                WbEvent::TurnEnd { .. } => {
                    self.place_pending();
                    if let Some(session) = self.current.clone()
                        && self.person_turn
                    {
                        self.add(&session, stored.at, |day| day.agent_to_person += 1);
                    }
                    self.person_turn = false;
                }
                _ => {}
            }
        }
    }

    /// Reads the inbox rows this session sent. They wait while no Gateway session is known, so none is lost.
    pub fn fold_inbox(&mut self, rows: &[Sent]) {
        let Some(session) = self.current.clone() else {
            return;
        };
        let after = self.inbox;
        for row in rows.iter().filter(|row| row.id > after) {
            self.inbox = row.id;
            match row.relation {
                // The recipient's parent is this session: the recipient is its child.
                InboxRelation::Parent => self.add(&session, row.at, |day| day.to_subsessions += 1),
                InboxRelation::Child => self.add(&session, row.at, |day| day.to_parent += 1),
                InboxRelation::Peer => self.add(&session, row.at, |day| day.to_other_sessions += 1),
                InboxRelation::Notice => {}
            }
        }
    }

    /// Reads the reports this session queued for its parent (`ids`, oldest first), seen at `now`.
    pub fn fold_reports(&mut self, ids: &[i64], now: i64) {
        let Some(session) = self.current.clone() else {
            return;
        };
        let after = self.reports;
        for id in ids.iter().filter(|id| **id > after) {
            self.reports = *id;
            self.add(&session, now, |day| day.to_parent += 1);
        }
    }

    /// Reads the local sessions this session's agent started (`(id, created_at)`): each is a started session and
    /// its start prompt.
    pub fn fold_children(&mut self, children: &[(String, i64)]) {
        let Some(session) = self.current.clone() else {
            return;
        };
        for (id, at) in children {
            if self.children.insert(id.clone()) {
                self.add(&session, *at, |day| {
                    day.subsessions_started += 1;
                    day.to_subsessions += 1;
                });
            }
        }
    }

    /// The body of `PUT /v1/agents/sessions/{id}/message-counts` for `session`, with the time of its newest event.
    /// None when nothing was counted for it.
    pub fn body(&self, session: &str, parent: Option<&str>) -> Option<(Value, i64)> {
        let counted = self.sessions.get(session).filter(|counted| !counted.days.is_empty())?;
        let skip = counted.days.len().saturating_sub(MAX_DAYS);
        let days: Map<String, Value> = counted
            .days
            .iter()
            .skip(skip)
            .map(|(day, counts)| (day.clone(), json!(counts_in_range(counts))))
            .collect();
        let body = json!({ "asOf": counted.as_of, "parentSessionId": parent, "days": days });
        Some((body, counted.as_of))
    }
}

/// A day's counts, each held to Gateway's limit of one billion.
fn counts_in_range(day: &Day) -> Day {
    let cap = |count: u64| count.min(1_000_000_000);
    Day {
        person_to_agent: cap(day.person_to_agent),
        agent_to_person: cap(day.agent_to_person),
        to_subsessions: cap(day.to_subsessions),
        to_parent: cap(day.to_parent),
        to_other_sessions: cap(day.to_other_sessions),
        subsessions_started: cap(day.subsessions_started),
    }
}

/// When each Gateway session last sent, so a running one sends at most once a minute, and the sessions whose Gateway
/// has no route for it. In memory: a new run asks again, so a Gateway that gains the route is found.
#[derive(Debug, Default)]
pub struct Uploads {
    last: HashMap<String, Instant>,
    sent: HashMap<String, i64>,
    unsupported: HashSet<String>,
}

impl Uploads {
    /// Whether `session` may send now. A final send ignores the minute, never a Gateway without the route.
    pub fn due(&mut self, session: &str, now: Instant, last: bool) -> bool {
        if self.unsupported.contains(session) {
            return false;
        }
        if !last && self.last.get(session).is_some_and(|at| now.duration_since(*at) < EVERY) {
            return false;
        }
        self.last.insert(session.to_string(), now);
        true
    }

    /// Whether `as_of` is news: Gateway has not taken counts up to it.
    pub fn news(&self, session: &str, as_of: i64) -> bool {
        self.sent.get(session).is_none_or(|sent| *sent < as_of)
    }

    /// What a send came to.
    pub fn record(&mut self, session: &str, as_of: i64, outcome: CountsUpload) {
        match outcome {
            CountsUpload::Sent => {
                self.sent.insert(session.to_string(), as_of);
            }
            CountsUpload::NotSupported => {
                self.unsupported.insert(session.to_string());
            }
            CountsUpload::Skipped | CountsUpload::Failed => {}
        }
    }
}

#[cfg(test)]
#[path = "message_counts_tests.rs"]
mod tests;
