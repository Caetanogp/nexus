//! The end-of-call card of a voice call ([`VoiceSummary`]) and the transcript lines it holds. The Assistant's pane
//! (`crate::agent`) keeps it in its thread and a Code session keeps it in its log (`wb_voice_call`), so it sits here,
//! below both. The call itself, which makes it, is the app's `voice`.

/// Who said a turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    You,
    Nexus,
}

/// One side of the call, as the transcript keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct VoiceTurn {
    pub who: Who,
    pub text: String,
    /// Epoch ms.
    pub at: i64,
}

/// The end-of-call card: how long, what Nexus did, and the transcript.
#[derive(Clone, Debug, PartialEq)]
pub struct VoiceSummary {
    /// "4 min", or "40 s" for a call under a minute.
    pub length: String,
    /// What Nexus did or asked for, one line each; on a call that only asked, what was asked.
    pub done: Vec<String>,
    /// Whether `done` names things Nexus did or asked for, not only questions.
    pub acted: bool,
    /// The line under the mark once the call ends (Ended): "4 min · 2 things to check".
    pub line: String,
    pub turns: Vec<VoiceTurn>,
    /// Epoch ms.
    pub started_at: i64,
}

/// A Code session keeps the card in its log as a typed event (`wb_voice_call`), and draws it again from there.
impl From<VoiceSummary> for nexus_workbench::event::VoiceCall {
    fn from(summary: VoiceSummary) -> Self {
        use nexus_workbench::event::{VoiceLine, VoiceSide};
        nexus_workbench::event::VoiceCall {
            started_at: summary.started_at,
            length: summary.length,
            line: summary.line,
            acted: summary.acted,
            done: summary.done,
            turns: summary
                .turns
                .into_iter()
                .map(|turn| VoiceLine {
                    who: match turn.who {
                        Who::You => VoiceSide::You,
                        Who::Nexus => VoiceSide::Nexus,
                    },
                    text: turn.text,
                    at: turn.at,
                })
                .collect(),
        }
    }
}

impl From<nexus_workbench::event::VoiceCall> for VoiceSummary {
    fn from(call: nexus_workbench::event::VoiceCall) -> Self {
        use nexus_workbench::event::VoiceSide;
        VoiceSummary {
            length: call.length,
            done: call.done,
            acted: call.acted,
            line: call.line,
            turns: call
                .turns
                .into_iter()
                .map(|line| VoiceTurn {
                    who: match line.who {
                        VoiceSide::You => Who::You,
                        VoiceSide::Nexus => Who::Nexus,
                    },
                    text: line.text,
                    at: line.at,
                })
                .collect(),
            started_at: call.started_at,
        }
    }
}
