use std::collections::{HashMap, HashSet, VecDeque};

use crate::event::{StoredEvent, WbEvent};

use super::RESULTS_HEADER;

pub(super) fn is_result_batch(event: &WbEvent) -> bool {
    matches!(event, WbEvent::User { text, from: Some(_), .. } if text.starts_with(RESULTS_HEADER))
}

/// Replays which prompt a turn took from the kept log.
pub(super) struct PromptQueue {
    riders: HashMap<i64, i64>,
    steered: HashSet<i64>,
    parked: HashSet<i64>,
    line: VecDeque<i64>,
    released: Option<i64>,
    last_end: i64,
}

impl PromptQueue {
    pub(super) fn new(kept: &[&StoredEvent]) -> Self {
        let mut riders = HashMap::new();
        for (at, row) in kept.iter().enumerate() {
            if !is_result_batch(&row.event) {
                continue;
            }
            // A batch may be sent with the person's following message in one turn.
            for later in &kept[at + 1..] {
                match later.event {
                    WbEvent::User { from: None, .. } => {
                        riders.insert(row.seq, later.seq);
                        break;
                    }
                    WbEvent::User { .. } | WbEvent::TurnStart { .. } => break,
                    _ => {}
                }
            }
        }
        let mut steered = HashSet::new();
        let mut parked = HashSet::new();
        for row in kept {
            match row.event {
                WbEvent::QueueSteer { seq } => {
                    steered.insert(seq);
                }
                WbEvent::QueueNoticeHold { seq, held: true } => {
                    parked.insert(seq);
                }
                _ => {}
            }
        }
        Self {
            riders,
            steered,
            parked,
            line: VecDeque::new(),
            released: None,
            last_end: 0,
        }
    }

    pub(super) fn carrier(&self, seq: i64) -> i64 {
        self.riders.get(&seq).copied().unwrap_or(seq)
    }

    pub(super) fn was_steered(&self, seq: i64) -> bool {
        self.steered.contains(&seq)
    }

    pub(super) fn is_parked(&self, seq: i64) -> bool {
        self.parked.contains(&seq)
    }

    pub(super) fn discard_previous_run(&mut self, mut dropped: impl FnMut(i64)) {
        self.line.retain(|&seq| {
            if seq <= self.last_end {
                if !self.steered.contains(&seq) {
                    dropped(seq);
                }
                false
            } else {
                true
            }
        });
    }

    pub(super) fn advance(&mut self, row: &StoredEvent) -> Option<i64> {
        match &row.event {
            // A linked steer can be acknowledged after the next turn starts. It cannot open that turn.
            WbEvent::User { from: Some(_), .. } if self.steered.contains(&row.seq) => {}
            WbEvent::User { .. } if !self.riders.contains_key(&row.seq) => self.line.push_back(row.seq),
            WbEvent::QueueCancel { seq } | WbEvent::QueueSteer { seq } => self.line.retain(|message| message != seq),
            WbEvent::QueueMove { seq, before } => {
                let mut moved: Vec<i64> = self.line.drain(..).collect();
                crate::queued_delivery::move_before(&mut moved, *seq, *before, |message| *message);
                self.line.extend(moved);
            }
            WbEvent::Session { .. } => self.discard_previous_run(|_| {}),
            // A provider can start the follow-up before the hold is logged.
            WbEvent::QueueNoticeHold { seq, held: false } => {
                self.parked.remove(seq);
                self.line.retain(|message| message != seq);
                self.released = Some(*seq);
            }
            WbEvent::TurnStart { .. } => {
                return self.released.take().or_else(|| {
                    if self.line.front().is_some_and(|seq| self.parked.contains(seq)) {
                        None
                    } else {
                        self.line.pop_front()
                    }
                });
            }
            WbEvent::TurnEnd { .. } => self.last_end = row.seq,
            _ => {}
        }
        None
    }
}
