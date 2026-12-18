//! A person's message to a session on another machine, told to its agent once.
//!
//! Each message has an id ([`new_id`]) that every send of it carries. A host that names
//! [`nexus_workbench::send_once::FEATURE`] keeps the ids it was sent, so a send whose answer was lost goes again
//! with the same id, and the agent is told once. An older host does not keep them: a lost answer there may hide a
//! message that arrived, so it is not sent again, and the person is told to check.

use std::future::Future;
use std::time::Duration;

use nexus_remote::CallError;
use serde_json::Value;

/// The waits before each send again after a lost answer, to a host that keeps ids.
pub const RETRY_AFTER: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(3)];

/// A new message's id.
pub fn new_id() -> String {
    format!("m_{}", uuid::Uuid::new_v4().simple())
}

/// A send that did not go through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    pub error: CallError,
    /// The host keeps message ids: a send again with the same id tells the agent once.
    pub keeps_ids: bool,
}

impl Failed {
    /// A failure before the message went out: an upload, or a session not known yet.
    pub fn not_sent(error: String) -> Failed {
        Failed {
            error: CallError::NotSent(error),
            keeps_ids: false,
        }
    }

    /// Whether the same message, with the same id, may be sent again without telling the agent twice.
    pub fn may_send_again(&self) -> bool {
        !matches!(self.error, CallError::MaybeApplied(_)) || self.keeps_ids
    }

    /// The error in words for the person.
    pub fn say(&self) -> String {
        match &self.error {
            CallError::MaybeApplied(error) => {
                format!("{error} Your message may have reached the session: check it before you send it again.")
            }
            CallError::NotSent(error) | CallError::Refused(error) => error.clone(),
        }
    }
}

/// Sends one message with `attempt`, which makes one send of it with its id. When the answer is lost and the host
/// keeps ids (`keeps_ids`), the same send goes again after each wait in `retry_after`.
pub async fn send<F, Fut>(keeps_ids: bool, retry_after: &[Duration], mut attempt: F) -> Result<Value, Failed>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Value, CallError>>,
{
    let mut waits = retry_after.iter();
    loop {
        let error = match attempt().await {
            Ok(answer) => return Ok(answer),
            Err(error) => error,
        };
        let lost = matches!(error, CallError::MaybeApplied(_));
        match waits.next() {
            Some(wait) if lost && keeps_ids => tokio::time::sleep(*wait).await,
            _ => return Err(Failed { error, keeps_ids }),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    const NO_WAIT: [Duration; 2] = [Duration::ZERO; 2];

    fn lost() -> CallError {
        CallError::MaybeApplied("Lost the connection to the machine.".into())
    }

    /// Sends with answers `answers` in turn; the number of sends made and the outcome.
    async fn run(keeps_ids: bool, answers: &[Result<Value, CallError>]) -> (usize, Result<Value, Failed>) {
        let made = Mutex::new(0);
        let sent = send(keeps_ids, &NO_WAIT, || {
            let mut made = made.lock().expect("made");
            let answer = answers[*made].clone();
            *made += 1;
            async move { answer }
        })
        .await;
        (made.into_inner().expect("made"), sent)
    }

    #[tokio::test]
    async fn a_lost_answer_is_sent_again_only_to_a_host_that_keeps_ids() {
        // Kept ids: the same message goes again, and the agent is told once.
        let (made, sent) = run(true, &[Err(lost()), Err(lost()), Ok(Value::Null)]).await;
        assert_eq!((made, sent), (3, Ok(Value::Null)));
        // Kept ids, every answer lost: it gives up, and a later send with the same id is safe.
        let (made, sent) = run(true, &vec![Err(lost()); 3]).await;
        assert_eq!(made, 3);
        let failed = sent.expect_err("lost");
        assert!(
            failed.may_send_again() && failed.say().contains("may have reached"),
            "{failed:?}"
        );
        // An older host: the message may have arrived, so it is not sent again.
        let (made, sent) = run(false, &[Err(lost())]).await;
        assert_eq!(made, 1);
        assert!(!sent.expect_err("lost").may_send_again());
    }

    #[tokio::test]
    async fn a_refused_or_unsent_message_is_not_sent_again_now() {
        for error in [
            CallError::Refused("No such session: t_1.".into()),
            CallError::NotSent("Not connected to this machine yet.".into()),
        ] {
            let (made, sent) = run(true, &[Err(error.clone())]).await;
            assert_eq!(made, 1);
            let failed = sent.expect_err("failed");
            assert!(failed.may_send_again(), "it did not arrive");
            assert_eq!(failed.say(), error.message());
        }
    }
}
