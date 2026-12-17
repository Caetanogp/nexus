use super::{Driver, Out, PromptState, Value, WbEvent, json};

impl Driver {
    pub(super) fn cancel(&mut self) -> Vec<Out> {
        if self.profile.is_generic() && self.prompt_state == PromptState::Running {
            self.prompt_state = PromptState::Stopping;
        }
        let mut out = Vec::new();
        if let Some(session) = self.session.clone() {
            let cancel = json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": session } });
            out.push(Out::Reply(cancel.to_string()));
        }
        for (request_id, asking) in self.asking.drain() {
            if let Some(call) = asking.call {
                self.open_calls.remove(&call);
            }
            out.push(Self::cancelled_approval(&asking.rpc));
            out.push(Out::Cancelled { request_id });
        }
        out
    }

    pub(super) fn cancelled_approval(rpc: &Value) -> Out {
        Self::answer(rpc, json!({ "outcome": { "outcome": "cancelled" } }))
    }

    pub(super) fn cancel_for_tool_failure(&mut self, text: String, out: &mut Vec<Out>) {
        self.own_output();
        self.tool_failure = Some(text.clone());
        out.push(Out::Event(WbEvent::Notice { text }));
        out.extend(self.cancel());
    }
}
