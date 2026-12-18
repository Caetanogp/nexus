//! A person's message to a session on another machine, told to its agent once.
//!
//! Each message has an id ([`new_id`]) that every send of it carries. A host that names
//! [`nexus_workbench::send_once::FEATURE`] keeps the ids it was sent, so a send whose answer was lost goes again
//! with the same id, and the agent is told once. An older host does not keep them: a lost answer there may hide a
//! message that arrived, so it is not sent again, and the person is told to check.

use std::future::Future;
use std::time::Duration;

use serde_json::Value;

/// What a send says when its answer never came back to this app. The host may have the message.
pub const ANSWER_LOST: &str = "The machine's answer was lost.";

/// The waits before each send again after a lost answer, to a host that keeps ids.
pub const RETRY_AFTER: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(3)];

/// A new message's id.
pub fn new_id() -> String {
    format!("m_{}", uuid::Uuid::new_v4().simple())
}

/// Whether `error` says the answer was lost, not that the host refused: the message may have arrived.
fn lost(error: &str) -> bool {
    error == ANSWER_LOST || error == nexus_remote::client::LOST
}

/// A send that did not go through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    pub error: String,
    /// The answer was lost, not refused: the message may have arrived.
    pub lost: bool,
    /// The host keeps message ids: a send again with the same id tells the agent once.
    pub keeps_ids: bool,
}

impl Failed {
    /// A failure that proves the message did not arrive.
    pub fn refused(error: String) -> Failed {
        Failed {
            error,
            lost: false,
            keeps_ids: false,
        }
    }

    /// Whether the same message, with the same id, may be sent again without telling the agent twice.
    pub fn may_send_again(&self) -> bool {
        !self.lost || self.keeps_ids
    }

    /// The error in words for the person.
    pub fn say(&self) -> String {
        if self.lost {
            format!(
                "{} Your message may have reached the session: check it before you send it again.",
                self.error
            )
        } else {
            self.error.clone()
        }
    }
}

/// Sends one message with `attempt`, which makes one send of it with its id. When the answer is lost and the host
/// keeps ids (`keeps_ids`), the same send goes again after each wait in `retry_after`.
pub async fn send<F, Fut>(keeps_ids: bool, retry_after: &[Duration], mut attempt: F) -> Result<Value, Failed>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    let mut waits = retry_after.iter();
    loop {
        let error = match attempt().await {
            Ok(answer) => return Ok(answer),
            Err(error) => error,
        };
        let lost = lost(&error);
        match waits.next() {
            Some(wait) if lost && keeps_ids => tokio::time::sleep(*wait).await,
            _ => {
                return Err(Failed { error, lost, keeps_ids });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    const NO_WAIT: [Duration; 2] = [Duration::ZERO; 2];

    /// Sends with answers `answers` in turn; the number of sends made and the outcome.
    async fn run(keeps_ids: bool, answers: &[Result<Value, &str>]) -> (usize, Result<Value, Failed>) {
        let made = Mutex::new(0);
        let sent = send(keeps_ids, &NO_WAIT, || {
            let mut made = made.lock().expect("made");
            let answer = answers[*made].clone().map_err(str::to_string);
            *made += 1;
            async move { answer }
        })
        .await;
        (made.into_inner().expect("made"), sent)
    }

    #[tokio::test]
    async fn a_lost_answer_is_sent_again_only_to_a_host_that_keeps_ids() {
        let relay_lost = nexus_remote::client::LOST;
        // Kept ids: the same message goes again, and the agent is told once.
        let (made, sent) = run(true, &[Err(relay_lost), Err(ANSWER_LOST), Ok(Value::Null)]).await;
        assert_eq!((made, sent), (3, Ok(Value::Null)));
        // Kept ids, every answer lost: it gives up, and a later send with the same id is safe.
        let (made, sent) = run(true, &vec![Err(relay_lost); 3]).await;
        assert_eq!(made, 3);
        let failed = sent.expect_err("lost");
        assert!(
            failed.may_send_again() && failed.say().contains("may have reached"),
            "{failed:?}"
        );
        // An older host: the message may have arrived, so it is not sent again.
        let (made, sent) = run(false, &[Err(relay_lost)]).await;
        assert_eq!(made, 1);
        assert!(!sent.expect_err("lost").may_send_again());
    }

    #[tokio::test]
    async fn a_refused_message_is_not_sent_again_now() {
        let (made, sent) = run(true, &[Err("No such session: t_1.")]).await;
        assert_eq!(made, 1);
        let failed = sent.expect_err("refused");
        assert!(failed.may_send_again(), "it did not arrive");
        assert_eq!(failed.say(), "No such session: t_1.");
    }
}
