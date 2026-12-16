use std::{future::poll_fn, pin::Pin, task::Poll};

use tokio::io::AsyncWrite;

use super::{AccessError, Approvals, LiveResult, Run, WRITE, Workbench};
use crate::event::{Decision, WbEvent};

pub(crate) struct DispatchedApproval(super::Decision);

impl DispatchedApproval {
    pub(crate) fn event(&self) -> WbEvent {
        let super::Decision { request_id, allow } = &self.0;
        WbEvent::ApprovalResolved {
            request_id: request_id.clone(),
            decision: if *allow { Decision::Allow } else { Decision::Deny },
            message: None,
        }
    }
}

#[derive(Default)]
pub(super) struct Reply {
    written: usize,
}

impl Reply {
    pub(super) fn started(&self) -> bool {
        self.written != 0
    }

    pub(super) async fn dispatch(
        &mut self,
        mut stdin: impl AsyncWrite + Unpin,
        (wb, run, approvals): (&Workbench, &Run, &Approvals),
        vote: super::Decision,
        line: &str,
    ) -> LiveResult<Option<DispatchedApproval>> {
        let body = line
            .strip_suffix('}')
            .ok_or("Invalid local ACP approval reply.")?
            .as_bytes();
        let history = wb.custom_acp_history();
        let sent = tokio::time::timeout(WRITE, async {
            loop {
                let final_bytes = self.written == body.len();
                let bytes = if final_bytes { b"}\n" } else { &body[self.written..] };
                let count = poll_fn(|cx| {
                    // Desktop authority precedes the approval gate. Only a nonblocking pipe
                    // poll runs under the gate, so closure never waits for pipe capacity.
                    match history.with_dispatch_owner(run, || {
                        approvals.while_reserved(&vote.request_id, || Pin::new(&mut stdin).poll_write(cx, bytes))
                    }) {
                        Ok(Some(Poll::Pending)) => Poll::Pending,
                        Ok(Some(Poll::Ready(result))) => Poll::Ready(result.map(Some).map_err(AccessError::from)),
                        Ok(None) => Poll::Ready(Ok(None)),
                        Err(error) => Poll::Ready(Err(error)),
                    }
                })
                .await?;
                let Some(count) = count else { return Ok(false) };
                // A Linux nonblocking pipe writes the final two bytes atomically. Until then
                // even a peer that parses without waiting for a newline sees incomplete JSON.
                if count == 0 || (final_bytes && count != bytes.len()) {
                    return Err(AccessError::from(
                        "The local ACP agent did not receive the approval reply.",
                    ));
                }
                self.written += count;
                if final_bytes {
                    return Ok(true);
                }
            }
        })
        .await
        .map_err(|_| "The local ACP agent stopped reading input.")??;
        Ok(sent.then_some(DispatchedApproval(vote)))
    }
}
