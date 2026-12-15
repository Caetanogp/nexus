use super::{Driver, Out, PromptState, Value, field, json};

const INVALID_REQUEST: i64 = -32600;
pub(super) const PERMISSION_METHOD: &str = "session/request_permission";

impl Driver {
    /// Reject a generic frame before it can affect a request or conversation.
    pub(super) fn reject_generic_frame(&mut self, message: &Value) -> Option<Vec<Out>> {
        let version_ok = field(message, "jsonrpc") == Some("2.0");
        let id = message.get("id").filter(|id| usable_id(id));
        let pending = id
            .and_then(Value::as_u64)
            .is_some_and(|id| self.asked.contains_key(&id));
        let has_result = message.get("result").is_some();
        let has_error = message.get("error").is_some();

        let method = message.get("method");
        let params = message.get("params");
        let response_fields = has_result || has_error;
        let request = method.is_some() || params.is_some() || (!response_fields && id.is_some() && !pending);
        if request {
            if let Some(id) = id
                && self.asking.values().any(|ask| &ask.rpc == id)
            {
                return Some(self.reject_generic_run("The agent reused a pending request ID."));
            }

            let method_present = method.is_some();
            let method = method
                .and_then(Value::as_str)
                .filter(|method| !method.trim().is_empty());
            let params_ok = params.is_none_or(|params| params.is_object() || params.is_array());
            if version_ok
                && method.is_some()
                && !has_result
                && !has_error
                && params_ok
                && (id.is_some() || message.get("id").is_none() && method != Some(PERMISSION_METHOD))
            {
                return None;
            }

            if pending && method.is_none() || response_fields && (pending || !method_present) {
                return Some(self.reject_generic_run("The agent sent an ambiguous RPC frame."));
            }
            if let Some(id) = id {
                if method == Some(PERMISSION_METHOD) {
                    return Some(self.approve(id.clone(), &message["params"], false));
                }
                return Some(vec![Out::Reply(
                    json!({
                        "jsonrpc": "2.0", "id": id,
                        "error": {"code": INVALID_REQUEST, "message": "Invalid ACP request."}
                    })
                    .to_string(),
                )]);
            }
            if message.get("id").is_some() || !method_present || method == Some(PERMISSION_METHOD) {
                return Some(self.reject_generic_run("The agent sent a request without a usable ID."));
            }
            return Some(Vec::new());
        }

        let error_ok = message.get("error").is_none_or(|error| {
            error.get("code").and_then(Value::as_i64).is_some() && field(error, "message").is_some()
        });
        if version_ok && id.is_some() && (has_result ^ has_error) && error_ok && params.is_none() {
            if pending
                && matches!(
                    message.pointer("/error/code").and_then(Value::as_i64),
                    Some(-32700 | INVALID_REQUEST | -32601 | -32602)
                )
            {
                let detail = field(&message["error"], "message").unwrap_or("Invalid ACP exchange.");
                return Some(self.reject_generic_run(&format!("The agent rejected the ACP request. {detail}")));
            }
            return None;
        }
        let uncorrelatable = id.is_none() && (has_result || has_error || message.get("id").is_some());
        if pending || (uncorrelatable && !self.asked.is_empty()) {
            return Some(self.reject_generic_run("The agent sent an invalid ACP response."));
        }
        Some(Vec::new())
    }

    pub(super) fn reject_generic_run(&mut self, reason: &str) -> Vec<Out> {
        self.asked.clear();
        if self.prompt_state != PromptState::Idle {
            self.closed = true;
            self.waiting.clear();
            let mut out = self.end_turn(None, Some(format!("{}: {reason}", self.profile.name)));
            out.push(Out::Close);
            out
        } else if self.session.is_some() {
            self.fail_opening(format!(
                "Nexus closed the ACP connection to {}. {reason}",
                self.profile.name
            ))
        } else if self.resume {
            self.refuse_resume(reason)
        } else {
            self.fail_opening(format!("{} could not start its protocol. {reason}", self.profile.name))
        }
    }
}

fn usable_id(id: &Value) -> bool {
    id.as_str().is_some_and(|id| !id.trim().is_empty()) || id.as_i64().is_some() || id.as_u64().is_some()
}
