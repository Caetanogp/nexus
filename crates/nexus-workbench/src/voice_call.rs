//! A voice call held in a session (the desktop's voice mode) leaves its end-of-call card in the session's log, as a
//! typed [`WbEvent::VoiceCall`]: reopening the session draws it again. Nexus writes it, not the agent, and no agent
//! reads it back.

use crate::event::{StoredEvent, VoiceCall, WbEvent};
use crate::{Result, Workbench};

impl Workbench {
    /// Records the card of a voice call that ended in session `thread_id`. A call where nothing was said has none.
    pub fn record_voice_call(&self, thread_id: &str, call: VoiceCall) -> Result<StoredEvent> {
        if call.turns.is_empty() {
            return Err("Nothing was said in the call, so it has no card.".into());
        }
        // The session must exist: an unknown id fails here, not as an orphan event.
        self.record(thread_id)?;
        self.append(thread_id, WbEvent::VoiceCall(call))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::event::{VoiceCall, VoiceLine, VoiceSide, WbEvent};

    #[test]
    fn a_voice_call_event_round_trips_as_contract_ts_reads_it() {
        let event = WbEvent::VoiceCall(VoiceCall {
            started_at: 1_000,
            length: "4 min".into(),
            line: "4 min · 1 question".into(),
            acted: false,
            done: vec!["Asked: Run the tests.".into()],
            turns: vec![VoiceLine {
                who: VoiceSide::You,
                text: "Run the tests.".into(),
                at: 1_000,
            }],
        });
        let wire = json!({
            "kind": "voiceCall", "startedAt": 1_000, "length": "4 min", "line": "4 min · 1 question", "acted": false,
            "done": ["Asked: Run the tests."], "turns": [{ "who": "you", "text": "Run the tests.", "at": 1_000 }],
        });
        assert_eq!(serde_json::to_value(&event).expect("JSON"), wire);
        assert_eq!(serde_json::from_value::<WbEvent>(wire).expect("an event"), event);
    }
}
