//! Voice mode in the Assistant and in Code sessions, as the web builds it
//! (the web kit's `voice-call.ts`, `voice-ears.ts`, `voice-motion.ts`, and the web app's voice components).
//!
//! A hands-free call with Nexus. A voice button before the composer's send circle opens the pane (`pages/agent.rs`).
//! Each turn the person speaks is a normal ask in the Assistant's conversation; Nexus says the answer with the
//! Gateway's voice, or the Mac's own. The person can talk over it, by voice or with Space, mute, type, or end the call.
//! Esc or End leaves voice: the summary card lands in the thread, and each write the call asked for lands after it as
//! its approval card. Voice never approves a write.
//!
//! - `call.rs`: the call's ten states and its turns, without GPUI.
//! - `spoken.rs`: what Nexus says for an answer, the echo filter, and the end-of-call card.
//! - `motion.rs`: the mark's motion maths. `mark.rs` draws it.
//! - `ears.rs`: the microphone and the speech service, dictation's path. `ask.rs`: a turn's ask.
//! - `microphone.rs`: the call's microphone, with the Mac's echo cancellation (`voice_io.rs`) where it can.
//! - `sentences.rs`: the answer cut into sentences as it streams. `reveal.rs`: when each spoken word shows.
//! - `gateway_voice.rs`: the Gateway's voice (ElevenLabs), a sentence at a time. `speaker.rs`: the system voice it
//!   falls back on. `latency.rs`: how long a turn waits for its first sound, for the debug log.
//! - `pane.rs`: the pane, which runs the call. `summary.rs`: the card in the thread.
//! - `stream.rs`: an answer said as it streams, the Assistant's and every relayed turn's: one cut, one budget.
//! - `relay.rs`: a Code session's call: each spoken turn goes to the session's agent, and its answer is said as it
//!   streams. A side chat's call relays the same way. `chat_relay.rs`: the main chat's and the panel's.

mod ask;
pub mod call;
pub mod chat_relay;
pub mod ears;
/// Stand-ins for the app's tests too: `cfg(test)` is set only for this crate's own tests.
#[cfg(any(test, feature = "test-support"))]
pub mod fakes;
pub mod gateway_voice;
mod latency;
mod mark;
pub mod mic;
pub mod mic_view;
mod microphone;
pub mod motion;
pub mod pane;
pub mod relay;
pub mod reveal;
mod sentences;
pub mod speaker;
pub mod spoken;
pub mod stream;
mod summary;
#[cfg(target_os = "macos")]
mod voice_io;

pub use ears::Hearing;
pub use pane::{VoiceEvent, VoicePane};
pub use spoken::VoiceSummary;
pub use summary::card as summary_card;
