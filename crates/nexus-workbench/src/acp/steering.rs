use super::{Asked, Driver, Out, Value};

/// How an ACP profile can send input into a turn already under way.
#[derive(Clone, Copy)]
pub enum Steering {
    /// The agent queues input for another turn.
    None,
    /// The agent advertises the OpenCode steering extension during initialization.
    Extension,
}

impl Steering {
    pub(crate) const fn supports_steering(self) -> bool {
        !matches!(self, Self::None)
    }

    pub(super) fn before_initialize(self) -> Self {
        self.initialized(&Value::Null)
    }

    pub(super) fn initialized(self, result: &Value) -> Self {
        match self {
            Self::Extension if result.pointer("/_meta/steering/supported") != Some(&Value::Bool(true)) => Self::None,
            mode => mode,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum SteerOrigin {
    Linked(i64),
    Notice,
}

impl Driver {
    pub(super) fn steer(&mut self, origin: SteerOrigin, text: String) -> Vec<Out> {
        if self.closed {
            return self.steer_refused(origin, text);
        }
        let Some(session) = &self.session else {
            return self.steer_refused(origin, text);
        };
        let params = Self::prompt_params(session, &text, Vec::new());
        match self.steering {
            Steering::Extension if self.prompt_state != super::PromptState::Idle || self.own_turn => {
                vec![self.request(Asked::Steer { origin, text }, "_session/steering", params)]
            }
            Steering::None | Steering::Extension => self.steer_refused(origin, text),
        }
    }

    fn steer_refused(&mut self, origin: SteerOrigin, text: String) -> Vec<Out> {
        match origin {
            SteerOrigin::Linked(seq) => vec![Out::LinkedSteer { seq, taken: false }],
            SteerOrigin::Notice => {
                let mut out = vec![Out::TurnQueued(crate::driver::QueuedTurn::Notice(text.clone()))];
                if self.running || self.own_turn {
                    self.waiting.push_back((text, Vec::new()));
                } else {
                    out.extend(self.prompt(text, Vec::new()));
                }
                out
            }
        }
    }

    pub(super) fn extension_answered(
        &mut self,
        origin: SteerOrigin,
        text: String,
        result: &Value,
        error: Option<String>,
    ) -> Vec<Out> {
        if error.is_some() || result.get("outcome").and_then(Value::as_str) != Some("injected") {
            return self.steer_refused(origin, text);
        }
        match origin {
            SteerOrigin::Linked(seq) => vec![Out::LinkedSteer { seq, taken: true }],
            SteerOrigin::Notice => vec![Out::NoticeInjected { text }],
        }
    }
}
