//! The phases of a remote's connection, and the one function that changes them: [`next`].
//!
//! The model keeps only what decides a change of phase: the phase, the backoff step and the mode.
//! The error text, the host and the attempt count stay in the loop. So the state space is finite, and
//! `tests/connection_state.rs` checks seven properties in every reachable state.
//! The reconnect loop `run` in `machine.rs` calls [`next`] for each change of phase that it makes.

/// How a remote tries again after a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    /// [`super::Remote::start`]: the loop waits for the backoff, then tries again by itself.
    Automatic,
    /// [`super::Remote::start_manual`]: the person or the open view must try again.
    Manual,
}

/// Where a remote's connection stands. Each phase gives one [`super::Status`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Phase {
    /// A try is in progress. Status `Connecting`.
    Connecting,
    /// A connection is in use. Status `Connected`.
    Connected,
    /// Automatic: the next try starts after the backoff. Status `Unreachable`, retry in N s.
    Waiting,
    /// Manual: the person or the open view must try again. Status `Unreachable`, retry in 0 s.
    AskRetry,
    /// A failure that cannot heal. Status `Unreachable`, retry in 0 s.
    GaveUp,
    /// The host speaks another protocol. Status `NeedsUpdate`.
    NeedsUpdate,
    /// A silent update or "Update now" is in progress. Status `Updating`.
    Updating,
    /// Paused: a cloud machine is asleep. Status `Closed`.
    Held,
    /// The remote stops for good. Status `Closed`.
    Closed,
}

/// What can happen to a remote. The loop sends the first six, `TryAgain` after a wake, and `Hold` and `Resume`.
/// No code sends the other four yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Event {
    /// A try reaches a host that speaks this protocol.
    Connected,
    /// A try fails. `heals`: waiting can fix the failure.
    Failed { heals: bool },
    /// The host speaks another protocol.
    OtherProtocol,
    /// The connection ends. `lasted`: it was up for at least `Backoff::healthy`.
    Dropped { lasted: bool },
    /// The loop ends the connection to an older host, to replace that host.
    Replaced,
    /// The backoff wait ends.
    WaitOver,
    /// Start a try now.
    TryAgain,
    /// The open view of a manual remote tries again.
    ViewRetry,
    /// A cloud machine goes to sleep.
    Hold,
    /// The machine wakes.
    Resume,
    /// A silent update or "Update now" starts.
    UpdateStarted,
    /// The update ends.
    UpdateEnded,
    /// The remote stops for good.
    Close,
}

/// The highest backoff step. The wait is `first × 2^step`, at most `max`.
/// In the range that `Backoff` supports, the wait reaches `max` by this step.
pub const MAX_STEP: u8 = 16;

/// A remote's state, as far as a change of phase needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct State {
    pub phase: Phase,
    /// The index of the next backoff wait, from 0 to [`MAX_STEP`].
    pub step: u8,
    pub mode: Mode,
}

impl State {
    /// A new remote: it starts with a try, at the first wait.
    pub fn start(mode: Mode) -> State {
        State {
            phase: Phase::Connecting,
            step: 0,
            mode,
        }
    }

    fn to(self, phase: Phase) -> State {
        State { phase, ..self }
    }

    fn to_first(self, phase: Phase) -> State {
        State { phase, step: 0, ..self }
    }

    /// A healing failure waits for the backoff when automatic, and for the person when manual.
    fn to_retry(self) -> State {
        match self.mode {
            Mode::Automatic => self.to(Phase::Waiting),
            Mode::Manual => self.to(Phase::AskRetry),
        }
    }
}

/// The state after `event`. An event that does not apply to the phase changes nothing.
pub fn next(state: State, event: Event) -> State {
    use Event as E;
    match state.phase {
        Phase::Connecting => match event {
            E::Connected => state.to(Phase::Connected),
            E::Failed { heals: true } => state.to_retry(),
            E::Failed { heals: false } => state.to_first(Phase::GaveUp),
            E::OtherProtocol => state.to(Phase::NeedsUpdate),
            E::UpdateStarted => state.to(Phase::Updating),
            E::Hold => state.to_first(Phase::Held),
            E::Close => state.to_first(Phase::Closed),
            E::Dropped { .. } | E::Replaced | E::WaitOver | E::TryAgain | E::ViewRetry | E::Resume | E::UpdateEnded => {
                state
            }
        },
        Phase::Connected => match event {
            E::Dropped { lasted: true } => match state.mode {
                Mode::Automatic => state.to_first(Phase::Connecting),
                Mode::Manual => state.to(Phase::AskRetry),
            },
            E::Dropped { lasted: false } => state.to_retry(),
            E::Replaced | E::TryAgain => state.to(Phase::Connecting),
            E::UpdateStarted => state.to(Phase::Updating),
            E::Hold => state.to_first(Phase::Held),
            E::Close => state.to_first(Phase::Closed),
            E::Connected
            | E::Failed { .. }
            | E::OtherProtocol
            | E::WaitOver
            | E::ViewRetry
            | E::Resume
            | E::UpdateEnded => state,
        },
        Phase::Waiting => match event {
            E::WaitOver => State {
                phase: Phase::Connecting,
                step: (state.step + 1).min(MAX_STEP),
                mode: state.mode,
            },
            E::TryAgain => state.to(Phase::Connecting),
            E::Hold => state.to_first(Phase::Held),
            E::Close => state.to_first(Phase::Closed),
            E::Connected
            | E::Failed { .. }
            | E::OtherProtocol
            | E::Dropped { .. }
            | E::Replaced
            | E::ViewRetry
            | E::Resume
            | E::UpdateStarted
            | E::UpdateEnded => state,
        },
        Phase::AskRetry => match event {
            E::TryAgain | E::ViewRetry => state.to(Phase::Connecting),
            E::Hold => state.to_first(Phase::Held),
            E::Close => state.to_first(Phase::Closed),
            E::Connected
            | E::Failed { .. }
            | E::OtherProtocol
            | E::Dropped { .. }
            | E::Replaced
            | E::WaitOver
            | E::Resume
            | E::UpdateStarted
            | E::UpdateEnded => state,
        },
        Phase::GaveUp => match event {
            E::TryAgain => state.to(Phase::Connecting),
            E::Hold => state.to_first(Phase::Held),
            E::Close => state.to_first(Phase::Closed),
            E::Connected
            | E::Failed { .. }
            | E::OtherProtocol
            | E::Dropped { .. }
            | E::Replaced
            | E::WaitOver
            | E::ViewRetry
            | E::Resume
            | E::UpdateStarted
            | E::UpdateEnded => state,
        },
        Phase::NeedsUpdate => match event {
            E::UpdateStarted => state.to(Phase::Updating),
            E::TryAgain => state.to(Phase::Connecting),
            E::Hold => state.to_first(Phase::Held),
            E::Close => state.to_first(Phase::Closed),
            E::Connected
            | E::Failed { .. }
            | E::OtherProtocol
            | E::Dropped { .. }
            | E::Replaced
            | E::WaitOver
            | E::ViewRetry
            | E::Resume
            | E::UpdateEnded => state,
        },
        Phase::Updating => match event {
            E::UpdateEnded => state.to_first(Phase::Connecting),
            E::Hold => state.to_first(Phase::Held),
            E::Close => state.to_first(Phase::Closed),
            E::Connected
            | E::Failed { .. }
            | E::OtherProtocol
            | E::Dropped { .. }
            | E::Replaced
            | E::WaitOver
            | E::TryAgain
            | E::ViewRetry
            | E::Resume
            | E::UpdateStarted => state,
        },
        Phase::Held => match event {
            E::Resume => state.to_first(Phase::Connecting),
            E::Close => state.to_first(Phase::Closed),
            E::Connected
            | E::Failed { .. }
            | E::OtherProtocol
            | E::Dropped { .. }
            | E::Replaced
            | E::WaitOver
            | E::TryAgain
            | E::ViewRetry
            | E::Hold
            | E::UpdateStarted
            | E::UpdateEnded => state,
        },
        Phase::Closed => match event {
            E::Connected
            | E::Failed { .. }
            | E::OtherProtocol
            | E::Dropped { .. }
            | E::Replaced
            | E::WaitOver
            | E::TryAgain
            | E::ViewRetry
            | E::Hold
            | E::Resume
            | E::UpdateStarted
            | E::UpdateEnded
            | E::Close => state,
        },
    }
}
