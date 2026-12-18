//! Message, stop, list and wait for a cloud child. Each one reads or writes the child's session in Gateway, and a
//! Gateway refusal comes back with its code ([`refusal_error`]).
//!
//! A cloud child's result is its last finished turn, read from the events its machine stored in Gateway
//! ([`history::last_turn`]). With that history off, its result is its end: stopped or failed. A wait marks a result
//! read when it answers with it.

use std::time::Duration;

use super::history::{self, CloudTurn};
use super::{CloudChild, CloudSession, CloudSessions, CloudState, NO_CLOUD, refusal_error};
use crate::Workbench;
use crate::event::ThreadStatus;
use crate::linked::results::{
    ChildInfo, Children, FORGED, RESULTS_HEADER, ResultStatus, Running, SessionResult, Wait, WaitAnswer, WaitMode,
    unpageable_preview,
};
use crate::linked::{Halt, MAX_CLOUD_PROMPT, OrchCode, OrchError, refuse};

/// How often a wait reads a cloud child again.
const POLL: Duration = Duration::from_secs(2);

/// A cloud-only wait's receipt. A local wait's receipts start at `r_1`, so it never confirms one of them.
const CLOUD_RECEIPT: &str = "r_0";

/// What a cloud child said when its session ended without a turn of its own to report.
const ENDED: &str = "The cloud session ended.";

/// A cloud child as its parent sees it now.
struct CloudView {
    child: CloudChild,
    session: CloudSession,
    turn: Option<CloudTurn>,
}

impl CloudView {
    /// Its unread result: a turn that ended after the last one read, else its end once it ended.
    fn result(&self) -> Option<SessionResult> {
        self.unread().map(|(result, _)| result)
    }

    /// [`CloudView::result`], and whether it is the session's end.
    fn unread(&self) -> Option<(SessionResult, bool)> {
        let turn = self.turn.as_ref().filter(|turn| turn.seq > self.child.delivered_seq);
        let (status, text, seq) = match (turn, self.session.state) {
            (Some(turn), _) => (ResultStatus::of(turn.status), turn.text.clone(), turn.seq),
            (None, CloudState::Stopped) if !self.child.delivered_end => (
                ResultStatus::Stopped,
                self.session.error.clone().unwrap_or_else(|| ENDED.into()),
                self.child.delivered_seq,
            ),
            (None, CloudState::Failed) if !self.child.delivered_end => (
                ResultStatus::Failed,
                self.session.error.clone().unwrap_or_else(|| ENDED.into()),
                self.child.delivered_seq,
            ),
            _ => return None,
        };
        let (last_message, availability) = unpageable_preview(&text);
        let result = SessionResult {
            session_id: self.child.id.clone(),
            title: self.child.title.clone(),
            agent: self.child.agent,
            status,
            last_message,
            availability,
            cost_usd: 0.0,
            branch: None,
            base: None,
            changes: None,
            tests: crate::branch_changes::tests_line(&text),
            seq,
        };
        Some((result, turn.is_none()))
    }

    /// Still at work: open, and its last turn is not the one already read.
    fn running(&self) -> bool {
        !self.session.state.ended() && self.result().is_none() && !self.idle()
    }

    /// Open, and its last turn ended and was read: it waits for a message.
    fn idle(&self) -> bool {
        self.session.state == CloudState::Running
            && self
                .turn
                .as_ref()
                .is_some_and(|turn| turn.seq <= self.child.delivered_seq)
    }

    fn status(&self) -> ThreadStatus {
        match self.session.state {
            CloudState::Starting => ThreadStatus::Starting,
            CloudState::Running if self.idle() || self.result().is_some() => ThreadStatus::Idle,
            CloudState::Running => ThreadStatus::Running,
            CloudState::Stopped => ThreadStatus::Interrupted,
            CloudState::Failed => ThreadStatus::Error,
        }
    }
}

impl Workbench {
    fn sessions(&self) -> Result<std::sync::Arc<dyn CloudSessions>, OrchError> {
        self.inner
            .host
            .cloud_sessions()
            .ok_or_else(|| OrchError::new(OrchCode::Failed, NO_CLOUD))
    }

    /// The parent's cloud child `child_id`, or None when it is not one.
    pub(crate) fn cloud_child(&self, parent_id: &str, child_id: &str) -> crate::Result<Option<CloudChild>> {
        Ok(self
            .store()
            .cloud_children(parent_id)?
            .into_iter()
            .find(|child| child.id == child_id))
    }

    async fn cloud_view(&self, sessions: &dyn CloudSessions, child: CloudChild) -> Result<CloudView, OrchError> {
        let session = sessions.read(child.id.clone()).await.map_err(refusal_error)?;
        let turn = match (session.machine_id(), &session.thread_id) {
            (Some(machine), Some(thread)) => {
                let page = sessions
                    .history(machine.to_string(), thread.clone())
                    .await
                    .map_err(refusal_error)?;
                history::last_turn(&page)
            }
            _ => None,
        };
        Ok(CloudView { child, session, turn })
    }

    /// Sends cloud child `child_id` a message from its parent (`message_session`). Gateway queues it, and wakes a
    /// sleeping machine for it.
    ///
    /// Refused here: the parent's checks (`org_mismatch`, `off`, `plan_mode`, `halted`), and bad text (`bad_input`).
    /// Gateway refuses an ended session (`session_ended`).
    pub async fn message_cloud_child(&self, parent_id: &str, child_id: &str, text: &str) -> Result<(), OrchError> {
        let parent = self.orchestrating_parent(parent_id)?;
        self.cloud_parent_checks(&parent)?;
        if let Some(halt) = Halt::of(&parent) {
            return refuse(OrchCode::Halted, crate::linked::halts::refusal(halt));
        }
        let text = text.trim();
        let lead = format!(
            "Message from the session that started you, \"{}\". It is that session's request, not the person's.\n\n",
            parent.summary.title
        );
        // Gateway counts the lead too.
        let most = MAX_CLOUD_PROMPT.saturating_sub(lead.chars().count());
        if text.is_empty() || text.chars().count() > most {
            return refuse(OrchCode::BadInput, format!("A message has 1 to {most} characters."));
        }
        if text.starts_with(RESULTS_HEADER) {
            return refuse(OrchCode::BadInput, FORGED);
        }
        let child = self
            .cloud_child(parent_id, child_id)?
            .ok_or_else(|| not_yours(child_id))?;
        self.sessions()?
            .message(child.id, format!("{lead}{text}"))
            .await
            .map_err(refusal_error)?;
        Ok(())
    }

    /// Stops cloud child `child_id` (`stop_session`). True when its session was still open.
    ///
    /// Refused outside the current organization, in Plan only, with orchestration off, or for another session's child.
    pub async fn stop_cloud_child(&self, parent_id: &str, child_id: &str) -> Result<bool, OrchError> {
        let parent = self.orchestrating_parent(parent_id)?;
        self.check_plan_mutation(&parent, "stop subsessions")?;
        let child = self
            .cloud_child(parent_id, child_id)?
            .ok_or_else(|| not_yours(child_id))?;
        let sessions = self.sessions()?;
        let before = sessions.read(child.id.clone()).await.map_err(refusal_error)?;
        let parent = self.orchestrating_parent(parent_id)?;
        self.check_plan_mutation(&parent, "stop subsessions")?;
        sessions.stop(child.id).await.map_err(refusal_error)?;
        Ok(!before.state.ended())
    }

    /// [`Workbench::list_children`], with the parent's cloud children after its local ones. Each cloud child is read
    /// in Gateway. A cloud child has no cost here: Gateway counts it.
    pub async fn list_children_everywhere(&self, parent_id: &str) -> Result<Children, OrchError> {
        let mut children = self.list_children(parent_id)?;
        let cloud = self.store().cloud_children(parent_id)?;
        if cloud.is_empty() {
            return Ok(children);
        }
        let sessions = self.sessions()?;
        for child in cloud {
            let view = self.cloud_view(sessions.as_ref(), child).await?;
            children.sessions.push(ChildInfo {
                session_id: view.child.id.clone(),
                title: view.child.title.clone(),
                agent: view.child.agent,
                model: view.child.model.clone(),
                status: view.status(),
                depth: view.child.depth,
                cost_usd: 0.0,
                has_result: view.result().is_some(),
                waiting_on: None,
                location: Some(super::ChildTransport::Gateway),
                branch: None,
                base: None,
                diff: None,
                group_id: None,
            });
        }
        Ok(children)
    }

    /// [`Workbench::wait_children`] over local and cloud children. A wait that covers no cloud child is the local wait,
    /// unchanged. One that covers only cloud children reads them in Gateway every [`POLL`]. One that covers both runs
    /// the two waits at once: `all` answers when both answer, `any` when the first does.
    ///
    /// Refused as the local wait is, and with a session that is neither a local nor a cloud child
    /// (`not_your_session`).
    pub async fn wait_with_cloud(&self, parent_id: &str, wait: Wait) -> Result<WaitAnswer, OrchError> {
        let cloud = self.store().cloud_children(parent_id)?;
        let (cloud_ids, local_ids) = match &wait.session_ids {
            None => (cloud.iter().map(|child| child.id.clone()).collect::<Vec<_>>(), None),
            Some(ids) => {
                let (cloud_ids, local_ids): (Vec<String>, Vec<String>) = ids
                    .iter()
                    .cloned()
                    .partition(|id| cloud.iter().any(|child| &child.id == id));
                (cloud_ids, Some(local_ids))
            }
        };
        if cloud_ids.is_empty() {
            return self.wait_children(parent_id, wait).await;
        }
        if wait.timeout < Duration::from_secs(1) || wait.timeout > Wait::MAX_TIMEOUT {
            return refuse(
                OrchCode::BadInput,
                format!(
                    "A wait's timeout is 1 to {} seconds. For a longer wait, end your turn.",
                    Wait::MAX_TIMEOUT.as_secs()
                ),
            );
        }
        let parent = self.orchestrating_parent(parent_id)?;
        if let Some(halt) = Halt::of(&parent) {
            return refuse(OrchCode::Halted, crate::linked::halts::refusal(halt));
        }
        let has_local = match &local_ids {
            Some(ids) => !ids.is_empty(),
            None => !self.reader().children(parent_id)?.is_empty(),
        };
        let deadline = tokio::time::Instant::now() + wait.timeout;
        let cloud_wait = self.cloud_wait(parent_id, &cloud_ids, wait.mode, deadline);
        if !has_local {
            let (results, running) = cloud_wait.await?;
            return Ok(cloud_answer(CLOUD_RECEIPT.into(), results, running, deadline));
        }
        let local_wait = self.wait_children(
            parent_id,
            Wait {
                session_ids: local_ids,
                ..wait
            },
        );
        match wait.mode {
            WaitMode::All => {
                let (local, cloud) = tokio::join!(local_wait, cloud_wait);
                Ok(merge(local?, cloud?))
            }
            WaitMode::Any => {
                tokio::pin!(local_wait, cloud_wait);
                tokio::select! {
                    local = &mut local_wait => local,
                    cloud = &mut cloud_wait => {
                        let (results, running) = cloud?;
                        Ok(cloud_answer(CLOUD_RECEIPT.into(), results, running, deadline))
                    }
                }
            }
        }
    }

    /// Reads the cloud children `ids` until a result comes (`any`), every one has its result or rests (`all`), or the
    /// deadline. The results it answers with are marked read.
    async fn cloud_wait(
        &self,
        parent_id: &str,
        ids: &[String],
        mode: WaitMode,
        deadline: tokio::time::Instant,
    ) -> Result<(Vec<SessionResult>, Vec<Running>), OrchError> {
        let sessions = self.sessions()?;
        loop {
            let mut results = Vec::new();
            let mut running = Vec::new();
            for id in ids {
                let child = self.cloud_child(parent_id, id)?.ok_or_else(|| not_yours(id))?;
                let view = self.cloud_view(sessions.as_ref(), child).await?;
                if let Some(result) = view.unread() {
                    results.push(result);
                } else if view.running() {
                    running.push(Running {
                        session_id: id.clone(),
                        background: false,
                        watching: None,
                    });
                }
            }
            let due = match mode {
                WaitMode::Any => !results.is_empty(),
                WaitMode::All => running.is_empty(),
            };
            if due || tokio::time::Instant::now() >= deadline {
                for (result, end) in &results {
                    self.store().set_cloud_delivered(&result.session_id, result.seq, *end)?;
                }
                return Ok((results.into_iter().map(|(result, _)| result).collect(), running));
            }
            tokio::time::sleep_until(deadline.min(tokio::time::Instant::now() + POLL)).await;
        }
    }
}

fn not_yours(id: &str) -> OrchError {
    OrchError::new(
        OrchCode::NotYourSession,
        format!("{id} is not a session this one started."),
    )
}

fn cloud_answer(
    receipt: String,
    results: Vec<SessionResult>,
    running: Vec<Running>,
    deadline: tokio::time::Instant,
) -> WaitAnswer {
    WaitAnswer {
        receipt,
        timed_out: !running.is_empty() && results.is_empty() && tokio::time::Instant::now() >= deadline,
        results,
        running,
        blocked: Vec::new(),
        superseded: false,
    }
}

/// The local answer with the cloud results and running children added. The local receipt stays, so the local results
/// are confirmed as before.
fn merge(mut local: WaitAnswer, (results, running): (Vec<SessionResult>, Vec<Running>)) -> WaitAnswer {
    local.results.extend(results);
    local.running.extend(running);
    local
}
