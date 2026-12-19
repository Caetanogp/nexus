//! A message a session's agent sends through the `nexus` CLI (`nexus sessions send`): it goes to the target's inbox
//! as that session's, not as the person's.
//!
//! The command's environment names its session (`NEXUS_SESSION_ID`) and holds its run's send token
//! ([`crate::orchestra::SEND_TOKEN_VAR`]): the agent's own environment has it, and so does each terminal command the
//! agent wrote. The token allows this send and nothing else; the run's full grant token never reaches a terminal
//! command. A token that is not the run's is refused: the command never falls back to the person's path, which would
//! turn an agent's words into the person's.

use crate::Workbench;
use crate::linked::messages::SentMessage;
use crate::linked::{OrchCode, OrchError, refuse};

/// The refusal for a session id and token that do not belong together.
pub(crate) const NOT_ITS_RUN: &str = "That token is not the send token this session's agent runs with, or the \
                                      session is not running. Send from inside the session, or as the person.";

impl Workbench {
    /// `nexus sessions send` from session `sender_id`'s agent: `inbox_send` as that session, once `token` shows the
    /// command came from its current run.
    ///
    /// Refused: a token that is not the run's send token, or a session not running (`not_your_session`); then every
    /// refusal of [`Workbench::send_to_session`].
    pub async fn send_as_session(
        &self,
        sender_id: &str,
        token: &str,
        target_id: &str,
        text: &str,
        key: Option<&str>,
    ) -> Result<SentMessage, OrchError> {
        if !self.run_send_token_is(sender_id, token) {
            return refuse(OrchCode::NotYourSession, NOT_ITS_RUN);
        }
        self.send_to_session(sender_id, target_id, text, key).await
    }

    /// Whether `nexus sessions send` from session `sender_id`'s agent, with `token`, would reach each of `target_ids`:
    /// `ok`, or the refusal a send would give ([`Workbench::reach`]). A token that is not the run's refuses them all.
    pub fn reach_as_session(&self, sender_id: &str, token: &str, target_ids: &[String]) -> Vec<String> {
        let ours = self.run_send_token_is(sender_id, token);
        target_ids
            .iter()
            .map(|target| match ours {
                false => NOT_ITS_RUN.to_string(),
                true => self
                    .reach(sender_id, target)
                    .map_or_else(|refused| refused.message, |()| "ok".into()),
            })
            .collect()
    }
}
