use std::collections::HashSet;

use super::{Asking, Driver, Out, PromptState, Value, WbEvent, field, json};

mod preview;
pub(super) use preview::{ToolSnapshot, ToolUpdate};

const ALLOW_ONCE: &str = "allow_once";
const REJECT_ONCE: &str = "reject_once";
pub(super) const ALLOW_ALWAYS: &str = "allow_always";
const REJECT_ALWAYS: &str = "reject_always";

fn valid_generic_options(options: &[Value]) -> bool {
    let mut once = HashSet::new();
    let mut ids = HashSet::new();
    for option in options {
        let Some(kind @ (ALLOW_ONCE | REJECT_ONCE | ALLOW_ALWAYS | REJECT_ALWAYS)) = field(option, "kind") else {
            return false;
        };
        let Some(id) = field(option, "optionId").filter(|id| !id.trim().is_empty()) else {
            return false;
        };
        if field(option, "name").is_none()
            || !ids.insert(id)
            || (matches!(kind, ALLOW_ONCE | REJECT_ONCE) && !once.insert(kind))
        {
            return false;
        }
    }
    once.contains(ALLOW_ONCE) && once.contains(REJECT_ONCE)
}

impl Driver {
    pub(super) fn apply_tool_update(&mut self, id: &str, frame: &Value) -> ToolUpdate {
        let pending = self.asking.values().any(|ask| ask.call.as_deref() == Some(id));
        self.calls
            .entry(id.into())
            .or_default()
            .permission_snapshot
            .apply_update(frame, pending)
    }

    pub(super) fn generic_permission<'a>(
        &mut self,
        rpc: &Value,
        params: &'a Value,
        options: &[Value],
        valid_envelope: bool,
    ) -> Result<&'a str, Vec<Out>> {
        if self.prompt_state == PromptState::Idle {
            return Err(vec![Self::cancelled_approval(rpc)]);
        }
        let frame = &params["toolCall"];
        let id = field(frame, "toolCallId").filter(|id| !id.trim().is_empty());
        if self.matches_session(params)
            && let Some(id) = id
        {
            let eligible = valid_envelope
                && self.prompt_state == PromptState::Running
                && self.tool_failure.is_none()
                && valid_generic_options(options);
            let pending = self.asking.values().any(|ask| ask.call.as_deref() == Some(id));
            let call = self.calls.entry(id.into()).or_default();
            if call
                .permission_snapshot
                .apply_ask(frame, pending, eligible && !call.ended)
            {
                return Ok(id);
            }
            let mut out = self.cancel_tool_approvals(id);
            out.push(Self::cancelled_approval(rpc));
            return Err(out);
        }
        Err(vec![Self::cancelled_approval(rpc)])
    }

    pub(super) fn cancel_tool_approvals(&mut self, id: &str) -> Vec<Out> {
        self.open_calls.remove(id);
        let mut out = Vec::new();
        self.asking.retain(|request_id, ask| {
            if ask.call.as_deref() != Some(id) {
                return true;
            }
            out.push(Self::cancelled_approval(&ask.rpc));
            out.push(Out::Cancelled {
                request_id: request_id.clone(),
            });
            false
        });
        if !out.is_empty() {
            out.push(Out::Event(WbEvent::notice(
                "The agent changed or replaced the tool request. Nexus cancelled the pending approval.",
            )));
        }
        out
    }

    pub(super) fn resolve_approval(&mut self, request_id: &str, allow: bool, picked: Option<&Value>) -> Vec<Out> {
        let Some(asking) = self.asking.remove(request_id) else {
            return Vec::new();
        };
        let generic = self.profile.is_generic();
        let option = approval_option(&asking, allow, picked, generic);
        if (!allow || generic && option.is_none())
            && let Some(call) = &asking.call
        {
            self.open_calls.remove(call);
        }
        vec![approval_reply(&asking, option)]
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn local_approval_reply(&self, request_id: &str, allow: bool) -> Option<String> {
        let asking = self.asking.get(request_id).filter(|_| self.profile.is_generic())?;
        let option = approval_option(asking, allow, None, true)?;
        match approval_reply(asking, Some(option)) {
            Out::Reply(line) => Some(line),
            _ => None,
        }
    }
}

fn approval_option<'a>(asking: &'a Asking, allow: bool, picked: Option<&Value>, generic: bool) -> Option<&'a Value> {
    if generic {
        let kind = if allow { ALLOW_ONCE } else { REJECT_ONCE };
        option_of_kind(asking, kind).filter(|id| picked.is_none_or(|picked| picked == *id))
    } else {
        legacy_option(asking, allow, picked)
    }
}

fn approval_reply(asking: &Asking, option: Option<&Value>) -> Out {
    match option {
        Some(id) => Driver::answer(
            &asking.rpc,
            json!({ "outcome": { "outcome": "selected", "optionId": id } }),
        ),
        None => Driver::cancelled_approval(&asking.rpc),
    }
}

fn option_of_kind<'a>(asking: &'a Asking, kind: &str) -> Option<&'a Value> {
    asking
        .options
        .iter()
        .find(|option| field(option, "kind") == Some(kind))?
        .get("optionId")
}

fn legacy_option<'a>(asking: &'a Asking, allow: bool, picked: Option<&Value>) -> Option<&'a Value> {
    if allow {
        let explicit = picked.and_then(|picked| {
            asking
                .options
                .iter()
                .filter_map(|option| option.get("optionId"))
                .find(|id| *id == picked)
        });
        explicit.or_else(|| option_of_kind(asking, ALLOW_ONCE))
    } else {
        option_of_kind(asking, REJECT_ONCE).or_else(|| option_of_kind(asking, REJECT_ALWAYS))
    }
}
