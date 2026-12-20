use nexus_task::SpawnBoxed;
use std::collections::{HashMap, VecDeque};
use std::time::Instant;

use crate::linked::results::OWED_GRACE;

/// The origin of a notice delivered to the agent.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NoticeKind {
    Other,
    Watch,
}

/// What requested a turn before any input reaches the agent.
#[derive(Clone, Copy)]
pub(super) enum TurnCause<'a> {
    Ordinary,
    Message(Option<&'a crate::app_actions::setup_rights::Authority>),
    DriverInput(Option<&'a crate::app_actions::setup_rights::Authority>),
    DeferredInput(Option<&'a crate::app_actions::setup_rights::Authority>),
    Own,
    /// Nexus's notice, and the kind its `Notice` row is logged with.
    Notice(NoticeKind, Option<&'a crate::event::NoticeKind>),
    QueuedNotice(&'a str),
}

/// How far the notice reached in the agent input stream.
#[derive(PartialEq, Eq)]
enum Receipt {
    LinedUp,
    Sent,
    BetweenTurns,
}

struct Notice {
    text: String,
    kind: NoticeKind,
    /// The kind of its `Notice` row, which a lost watch notice's row keeps.
    row: Option<crate::event::NoticeKind>,
    deadline: Instant,
    receipt: Receipt,
    steered_turn: Option<String>,
    released_by: Option<String>,
}

/// Input awaiting a receipt or the turn that will answer it.
#[derive(Default)]
pub(super) struct SteeredNotices {
    notices: VecDeque<Notice>,
    expiry_armed: bool,
    /// Watch notices whose hold expired before any turn took them: the agent never read them. They go again as a
    /// turn of their own once the run is idle (`Workbench::redeliver_lost_notices`), with their row's kind.
    lost: Vec<(String, Option<crate::event::NoticeKind>)>,
    /// How many times each watch notice was sent again, by its text. A notice's text names its command's id.
    resent: HashMap<String, u8>,
}

pub(super) struct Admission {
    pub(super) park_message: bool,
    pub(super) has_open_turn: bool,
    pub(super) continues_notice: bool,
    pub(super) first: bool,
    pub(super) steerable: bool,
}

pub(super) fn admission(state: &crate::LiveState, person_message: bool, cause: TurnCause<'_>) -> Admission {
    let notice_holds = state.steered_notices.holds();
    let park_message = person_message && notice_holds;
    let has_open_turn = state.has_open_turn();
    let continues_notice = matches!(cause, TurnCause::Notice(..)) && notice_holds && !has_open_turn;
    let automatic = matches!(
        cause,
        TurnCause::Own | TurnCause::QueuedNotice(_) | TurnCause::DriverInput(_)
    );
    Admission {
        park_message,
        has_open_turn,
        continues_notice,
        first: !park_message && !continues_notice && (state.turns.is_empty() || (state.paused && automatic)),
        steerable: !state.paused && !park_message,
    }
}

impl SteeredNotices {
    pub(super) fn push(
        &mut self,
        text: String,
        kind: NoticeKind,
        row: Option<crate::event::NoticeKind>,
        steered_turn: Option<String>,
        now: Instant,
    ) {
        self.notices.push_back(Notice {
            text,
            kind,
            row,
            deadline: now + OWED_GRACE,
            receipt: Receipt::LinedUp,
            steered_turn,
            released_by: None,
        });
    }

    pub(super) fn sent(&mut self, text: &str) {
        if let Some(notice) = self
            .notices
            .iter_mut()
            .find(|notice| notice.receipt == Receipt::LinedUp && notice.text == text)
        {
            notice.receipt = Receipt::Sent;
        }
    }

    pub(super) fn taken(&mut self, texts: &[String], turn: Option<&crate::Turn>) -> bool {
        let mut watch_turn = false;
        let mut followed_notice = false;
        for text in texts {
            // A notice read after its hold expired is read all the same: it does not go again.
            self.lost.retain(|(lost, _)| lost.trim() != text.trim());
            let Some(index) = self
                .notices
                .iter()
                .position(|notice| notice.receipt == Receipt::Sent && notice.text.trim() == text.trim())
            else {
                continue;
            };
            if let Some(turn) = turn {
                let notice = &self.notices[index];
                let followed = turn.spontaneous && notice.steered_turn.as_deref() != Some(turn.id.as_str());
                followed_notice |= followed;
                watch_turn |= followed && notice.kind == NoticeKind::Watch;
                self.notices.remove(index);
            } else {
                // Claude can replay the notice before it emits anything that opens the next turn.
                self.notices[index].receipt = Receipt::BetweenTurns;
            }
        }
        if followed_notice && let Some(turn) = turn {
            for notice in &mut self.notices {
                if notice.released_by.as_deref() == Some(turn.id.as_str()) {
                    notice.released_by = None;
                }
            }
        }
        watch_turn
    }

    pub(super) fn opened(&mut self, cause: TurnCause<'_>, turn_id: &str) -> bool {
        let mut followed_watch = false;
        let mut followed_notice = false;
        self.notices.retain(|notice| {
            if notice.receipt != Receipt::BetweenTurns {
                return true;
            }
            followed_notice = true;
            followed_watch |= notice.kind == NoticeKind::Watch;
            false
        });
        match cause {
            TurnCause::Ordinary | TurnCause::Message(_) | TurnCause::DriverInput(_) | TurnCause::DeferredInput(_) => {
                false
            }
            TurnCause::Own => {
                // Without a matching receipt, the new turn can settle without waiting for another notice.
                // A late exact receipt restores the holds for other notices this turn could still leave unread.
                if !followed_notice {
                    for notice in &mut self.notices {
                        if notice.receipt == Receipt::Sent && notice.released_by.is_none() {
                            notice.released_by = Some(turn_id.into());
                        }
                    }
                }
                followed_watch
            }
            TurnCause::Notice(kind, _) => kind == NoticeKind::Watch,
            TurnCause::QueuedNotice(text) => self.take_sent(text) == Some(NoticeKind::Watch),
        }
    }

    pub(super) fn take_sent(&mut self, text: &str) -> Option<NoticeKind> {
        let index = self
            .notices
            .iter()
            .position(|notice| notice.receipt == Receipt::Sent && notice.text == text)?;
        self.notices.remove(index).map(|notice| notice.kind)
    }

    pub(super) fn holds(&self) -> bool {
        let now = Instant::now();
        self.notices
            .iter()
            .any(|notice| notice.deadline > now && notice.released_by.is_none())
    }

    fn next_expiry(&self) -> Option<Instant> {
        self.notices.front().map(|notice| notice.deadline)
    }

    /// Drops the notices whose hold ended. A watch notice no turn took is kept as lost, to go again. One Claude replayed
    /// between turns (`Receipt::BetweenTurns`) reached the agent, so it is not lost.
    pub(super) fn expire(&mut self, now: Instant) -> bool {
        let before = self.notices.len();
        let lost = &mut self.lost;
        self.notices.retain(|notice| {
            let keep = notice.deadline > now;
            if !keep && notice.kind == NoticeKind::Watch && notice.receipt != Receipt::BetweenTurns {
                lost.push((notice.text.clone(), notice.row.clone()));
            }
            keep
        });
        self.notices.len() != before
    }

    /// The lost watch notices, oldest first, with their row's kind, taken to be sent again.
    pub(super) fn take_lost(&mut self) -> Vec<(String, Option<crate::event::NoticeKind>)> {
        std::mem::take(&mut self.lost)
    }

    pub(super) fn has_lost(&self) -> bool {
        !self.lost.is_empty()
    }

    /// Counts one more sending of watch notice `text` and returns how many times it went again.
    pub(super) fn resend(&mut self, text: &str) -> u8 {
        let count = self.resent.entry(text.to_string()).or_default();
        *count = count.saturating_add(1);
        *count
    }

    /// Forgets watch notice `text`: it was given up.
    pub(super) fn forget(&mut self, text: &str) {
        self.resent.remove(text);
    }
}

impl crate::Workbench {
    pub(super) fn arm_notice_expiry(&self, id: &str, expected: &crate::Live) {
        let Some(live) = self.live(id).filter(|live| std::ptr::eq(live.as_ref(), expected)) else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        {
            let mut state = live.state();
            if state.steered_notices.expiry_armed || state.steered_notices.next_expiry().is_none() {
                return;
            }
            state.steered_notices.expiry_armed = true;
        }
        let (workbench, id, live) = (self.clone(), id.to_owned(), std::sync::Arc::downgrade(&live));
        runtime.spawn_boxed(async move {
            loop {
                let Some(run) = live.upgrade() else { break };
                let deadline = {
                    let mut state = run.state();
                    let Some(deadline) = state.steered_notices.next_expiry() else {
                        state.steered_notices.expiry_armed = false;
                        break;
                    };
                    deadline
                };
                drop(run);
                tokio::time::sleep_until(deadline.into()).await;
                let Some(run) = live.upgrade() else { break };
                if !workbench
                    .live(&id)
                    .is_some_and(|current| std::sync::Arc::ptr_eq(&current, &run))
                {
                    break;
                }
                let expired = run
                    .state()
                    .steered_notices
                    .expire(tokio::time::Instant::now().into_std());
                if expired {
                    // First: a notice that goes again starts a turn, so no result is offered for the turn it missed.
                    workbench.redeliver_lost_notices(&id, &run);
                    workbench.notice_wait_released(&id, &run);
                }
            }
        });
    }

    pub(super) fn notice_injected(&self, id: &str, live: &crate::Live, text: &str) {
        let released = {
            let mut state = live.state();
            state.steered_notices.take_sent(text).is_some()
                && !state.steered_notices.holds()
                && (state.turns.is_empty() || state.paused)
        };
        if released {
            self.notice_wait_released(id, live);
        }
    }

    /// Reserve a turn for an input the agent could not take during its current turn.
    pub(super) fn reserve_turn(
        &self,
        id: &str,
        live: &crate::Live,
        queued: crate::driver::QueuedTurn,
    ) -> crate::Result<()> {
        use crate::driver::QueuedTurn;
        let (person, cause) = match &queued {
            QueuedTurn::DriverInput(authority) => (true, TurnCause::DriverInput(authority.as_ref())),
            QueuedTurn::Notice(text) => (false, TurnCause::QueuedNotice(text)),
        };
        self.begin_turn_if(id, live, false, None, None, person, |_| true, cause)?;
        Ok(())
    }

    pub(super) fn begin_own_turn(&self, thread_id: &str, live: &crate::Live) -> crate::Result<()> {
        self.begin_automatic_turn(thread_id, live, TurnCause::Own)
    }

    pub(super) fn begin_automatic_turn(
        &self,
        thread_id: &str,
        live: &crate::Live,
        cause: TurnCause<'_>,
    ) -> crate::Result<()> {
        if self.open_automatic_turn(thread_id, live, cause)? {
            self.wake_turn_began(live);
            self.own_turn_begun(thread_id);
        }
        Ok(())
    }

    pub(super) fn open_automatic_turn(
        &self,
        thread_id: &str,
        live: &crate::Live,
        cause: TurnCause<'_>,
    ) -> crate::Result<bool> {
        let can_open =
            |state: &crate::LiveState| state.turns.is_empty() || (state.paused && matches!(cause, TurnCause::Own));
        if !can_open(&live.state()) {
            return Ok(false);
        }
        self.begin_turn_if(thread_id, live, false, None, None, false, can_open, cause)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gap_receipt_holds_until_its_own_turn() {
        let mut notices = SteeredNotices::default();
        let now = Instant::now();
        for text in ["first", "second"] {
            notices.push(text.into(), NoticeKind::Watch, None, Some("turn".into()), now);
            notices.sent(text);
        }
        notices.taken(&["first".into()], None);
        assert!(notices.holds());
        assert!(notices.opened(TurnCause::Own, "follow-up"));
        assert!(notices.holds(), "the second notice is still unread");

        assert!(notices.take_sent("second") == Some(NoticeKind::Watch));
        assert!(!notices.holds());
        assert!(!notices.opened(TurnCause::Own, "follow-up"));
    }

    #[test]
    fn a_refusal_releases_only_the_matching_notice() {
        let mut notices = SteeredNotices::default();
        let now = Instant::now();
        for (text, kind) in [("first", NoticeKind::Watch), ("second", NoticeKind::Other)] {
            notices.push(text.into(), kind, None, Some("turn".into()), now);
            notices.sent(text);
        }
        assert!(notices.take_sent("second") == Some(NoticeKind::Other));
        assert!(notices.holds());
        assert!(notices.take_sent("first") == Some(NoticeKind::Watch));
        assert!(!notices.holds());
    }

    #[test]
    fn an_intervening_turn_spends_gap_receipts_without_claiming_the_watch() {
        let mut notices = SteeredNotices::default();
        let now = Instant::now();
        for text in ["first", "second"] {
            notices.push(text.into(), NoticeKind::Watch, None, Some("turn".into()), now);
            notices.sent(text);
            notices.taken(&[text.into()], None);
        }
        assert!(!notices.opened(TurnCause::Ordinary, "prompt"));
        assert!(!notices.opened(TurnCause::Own, "follow-up"));
        assert!(!notices.holds());
    }

    #[test]
    fn one_own_turn_can_take_every_receipt_in_its_gap() {
        let mut notices = SteeredNotices::default();
        let now = Instant::now();
        for text in ["first", "second"] {
            notices.push(text.into(), NoticeKind::Watch, None, Some("turn".into()), now);
            notices.sent(text);
        }
        notices.taken(&["first".into(), "second".into()], None);
        assert!(notices.opened(TurnCause::Own, "follow-up"));
        assert!(!notices.opened(TurnCause::Own, "follow-up"));
        assert!(!notices.holds());
    }

    #[test]
    fn a_follow_up_without_a_matching_receipt_releases_the_hold_without_a_watch_origin() {
        let mut notices = SteeredNotices::default();
        let now = Instant::now();
        notices.push("watch".into(), NoticeKind::Watch, None, Some("source".into()), now);
        notices.sent("watch");
        assert!(notices.holds());
        assert!(!notices.opened(TurnCause::Own, "follow-up"));
        assert!(!notices.holds());
    }

    #[test]
    fn expiry_releases_the_hold_and_keeps_the_unread_watch_to_send_again() {
        let mut notices = SteeredNotices::default();
        let now = Instant::now();
        notices.push("watch".into(), NoticeKind::Watch, None, Some("turn".into()), now);
        notices.sent("watch");
        notices.push("other".into(), NoticeKind::Other, None, Some("turn".into()), now);
        assert!(!notices.expire(now));
        assert!(notices.expire(now + OWED_GRACE));
        assert!(!notices.expire(now + OWED_GRACE));
        assert!(!notices.holds());
        assert!(!notices.opened(TurnCause::Own, "follow-up"));
        assert_eq!(
            notices.take_lost(),
            [("watch".to_string(), None)],
            "only the watch notice goes again"
        );
        assert!(!notices.has_lost());
    }

    #[test]
    fn a_watch_read_late_or_replayed_between_turns_is_not_lost() {
        let mut notices = SteeredNotices::default();
        let now = Instant::now();
        for text in ["late", "replayed"] {
            notices.push(text.into(), NoticeKind::Watch, None, Some("turn".into()), now);
            notices.sent(text);
        }
        notices.taken(&["replayed".into()], None);
        assert!(notices.expire(now + OWED_GRACE));
        assert_eq!(notices.lost, [("late".to_string(), None)]);
        notices.taken(&["late".into()], None);
        assert!(!notices.has_lost(), "the agent read it after its hold expired");
    }

    #[test]
    fn each_resend_of_a_notice_is_counted_until_it_is_forgotten() {
        let mut notices = SteeredNotices::default();
        assert_eq!(notices.resend("watch"), 1);
        assert_eq!(notices.resend("watch"), 2);
        assert_eq!(notices.resend("other"), 1);
        notices.forget("watch");
        assert_eq!(notices.resend("watch"), 1);
    }
}
