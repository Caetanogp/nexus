use std::collections::HashMap;
use tokio::{sync::broadcast, time::Instant};
use uuid::Uuid;

use super::{Approvals, LiveResult, LocalEvent, Out, Result, Run, Say, WbEvent, Workbench, now_ms};
use crate::event::{Decision, ThreadStatus, TurnStatus};

pub(super) struct Turns<'a> {
    pub(super) wb: &'a Workbench,
    pub(super) run: &'a Run,
    output: &'a broadcast::Sender<LocalEvent>,
    undelivered_text: Vec<WbEvent>,
    pub(super) approvals: &'a Approvals,
    pending: HashMap<String, String>,
    dispatched: Option<super::DispatchedApproval>,
    pub(super) bound: bool,
    pub(super) active: Option<Turn>,
}

pub(super) struct Turn {
    id: String,
    started: Instant,
    stopping: bool,
}

impl<'a> Turns<'a> {
    pub(super) fn new(
        wb: &'a Workbench,
        run: &'a Run,
        output: &'a broadcast::Sender<LocalEvent>,
        approvals: &'a Approvals,
    ) -> Self {
        Self {
            wb,
            run,
            output,
            undelivered_text: Vec::new(),
            approvals,
            pending: Default::default(),
            dispatched: None,
            bound: false,
            active: None,
        }
    }

    pub(super) fn emit(&self, event: LocalEvent) {
        let approval = match &event {
            LocalEvent::Recorded {
                event: WbEvent::Approval { request_id, .. },
                ..
            } => Some(request_id.clone()),
            _ => None,
        };
        self.wb.custom_acp_history().publish_scoped(self.run, || {
            let send = || self.output.send(event).is_ok();
            if let Some(id) = approval {
                // Admission and publication are atomic. Take the owner gate before the approval gate.
                self.approvals.publish(id, send);
            } else {
                send();
            }
        });
    }

    fn record(&self, event: WbEvent, status: ThreadStatus) -> LiveResult<()> {
        let seq = self.save(&event, status)?;
        self.emit(LocalEvent::Recorded { seq, event });
        Ok(())
    }

    fn save(&self, event: &WbEvent, status: ThreadStatus) -> LiveResult<i64> {
        self.wb
            .custom_acp_history()
            .append_live(self.run, now_ms(), event, status)
    }

    pub(super) fn bind(&mut self, native_id: String, model: Option<String>) -> LiveResult<()> {
        self.wb.custom_acp_history().bind_live(self.run, &native_id)?;
        self.bound = true;
        self.emit(LocalEvent::Ready { native_id, model });
        Ok(())
    }

    pub(super) fn begin(&mut self, text: &str) -> LiveResult<()> {
        self.approvals.begin_turn();
        let id = Uuid::new_v4().to_string();
        self.record(WbEvent::TurnStart { turn_id: id.clone() }, ThreadStatus::Running)?;
        self.active = Some(Turn {
            id,
            started: Instant::now(),
            stopping: false,
        });
        self.record(
            WbEvent::User {
                text: text.into(),
                images: Vec::new(),
                from: None,
                inbox_ids: Vec::new(),
            },
            ThreadStatus::Running,
        )
    }

    fn status(&self) -> ThreadStatus {
        if !self.bound {
            ThreadStatus::Starting
        } else if !self.pending.is_empty() {
            ThreadStatus::Approval
        } else if self.active.is_some() {
            ThreadStatus::Running
        } else {
            ThreadStatus::Idle
        }
    }

    pub(super) fn event(&mut self, mut event: WbEvent) -> LiveResult<()> {
        match &mut event {
            WbEvent::Notice { .. } | WbEvent::Error { .. } => self.record(event, self.status()),
            WbEvent::Approval { request_id, .. } if self.active.is_some() => {
                let id = Uuid::new_v4().to_string();
                let driver_id = std::mem::replace(request_id, id.clone());
                self.expire(driver_id.clone())?;
                let seq = self.save(&event, ThreadStatus::Approval)?;
                self.pending.insert(driver_id, id);
                self.emit(LocalEvent::Recorded { seq, event });
                Ok(())
            }
            WbEvent::Text { .. } | WbEvent::Thinking { .. } if self.active.is_some() => {
                let history = self.wb.custom_acp_history();
                match history.append_live(self.run, now_ms(), &event, self.status()) {
                    Ok(seq) => {
                        self.emit(LocalEvent::Recorded { seq, event });
                        Ok(())
                    }
                    Err(error) => {
                        self.undelivered_text.push(event);
                        Err(error)
                    }
                }
            }
            WbEvent::Tool { .. } | WbEvent::ToolResult { .. } if self.active.is_some() => {
                self.record(event, self.status())
            }
            _ => Ok(()),
        }
    }

    fn resolve(&mut self, driver_id: &str, decision: Decision) -> LiveResult<()> {
        let Some(request_id) = self.pending.get(driver_id).cloned() else {
            return Ok(());
        };
        self.approvals.expire(&request_id);
        let status = if self.pending.len() == 1 {
            ThreadStatus::Running
        } else {
            ThreadStatus::Approval
        };
        self.record(approval_resolved(request_id, decision), status)?;
        self.pending.remove(driver_id);
        Ok(())
    }

    pub(super) fn close_approvals(&self) {
        self.approvals.close();
    }

    /// Revoke a replaced or withdrawn ask before any writes from this driver batch await.
    pub(super) fn revoke(&self, driver_id: &str) {
        if let Some(id) = self.pending.get(driver_id) {
            self.approvals.expire(id);
        }
    }

    pub(super) fn expire(&mut self, driver_id: String) -> LiveResult<()> {
        self.resolve(&driver_id, Decision::Expired)
    }

    pub(super) fn complete(&mut self, error: Option<String>, interrupted: bool) -> LiveResult<()> {
        if self.active.is_none() {
            if let Some(text) = error {
                self.event(WbEvent::Error { text, detail: None })?;
            }
            return Ok(());
        }
        self.complete_turn(error, interrupted, ThreadStatus::Idle)
    }

    fn complete_turn(&mut self, error: Option<String>, interrupted: bool, next: ThreadStatus) -> LiveResult<()> {
        self.approvals.pause();
        for driver_id in self.pending.keys().cloned().collect::<Vec<_>>() {
            self.expire(driver_id)?;
        }
        let Some(turn) = &self.active else {
            return Ok(());
        };
        self.record(turn.ended(error, interrupted), next)?;
        self.active = None;
        Ok(())
    }

    pub(super) fn reserved_driver_id(&self, request_id: &str) -> Option<&str> {
        self.approvals.while_reserved(request_id, || ())?;
        self.pending
            .iter()
            .find_map(|(driver_id, id)| (id == request_id).then_some(driver_id.as_str()))
    }

    pub(super) async fn decide(&mut self, driver_id: &str, dispatched: super::DispatchedApproval) -> LiveResult<()> {
        let request_id = self.pending.remove(driver_id).expect("dispatch has a pending approval");
        self.approvals.expire(&request_id);
        self.dispatched = Some(dispatched);
        let dispatched = self.dispatched.as_ref().expect("the approval reply reached the pipe");
        let (seq, event) = self
            .wb
            .custom_acp_history()
            .append_dispatched_approval(self.run, dispatched, self.status())
            .await?;
        self.dispatched = None;
        self.emit(LocalEvent::Recorded { seq, event });
        Ok(())
    }

    pub(super) fn interrupt(&mut self, deadline: &mut Option<Instant>) -> Option<Say> {
        let turn = self.active.as_mut().filter(|turn| !turn.stopping)?;
        self.approvals.pause();
        turn.stopping = true;
        *deadline = Some(Instant::now() + self.wb.config().interrupt_grace);
        Some(Say::Interrupt { request: String::new() })
    }

    pub(super) fn retain_pending_text(&mut self, output: impl IntoIterator<Item = Out>) {
        if self.active.is_some() {
            self.undelivered_text
                .extend(output.into_iter().filter_map(|item| match item {
                    Out::Event(event @ (WbEvent::Text { .. } | WbEvent::Thinking { .. })) => Some(event),
                    _ => None,
                }));
        }
    }

    pub(super) fn end(mut self, result: Result<()>, reaped: bool) -> Result<()> {
        let error = result.as_ref().err().cloned();
        let mut events = std::mem::take(&mut self.undelivered_text);
        events.extend(
            self.pending
                .drain()
                .map(|(_, request_id)| approval_resolved(request_id, Decision::Expired)),
        );
        if let Some(turn) = self.active.take() {
            events.push(turn.ended(error, true));
        } else if let Some(text) = error {
            events.push(WbEvent::Error { text, detail: None });
        }
        let sequences = self.wb.custom_acp_history().finish_with_events(
            self.run,
            self.bound,
            reaped,
            crate::store::custom::CustomExitEvents {
                dispatched: self.dispatched.as_ref(),
                events: &events,
            },
        )?;
        let dispatched = self.dispatched.as_ref().map(super::DispatchedApproval::event);
        for (seq, event) in sequences.into_iter().zip(dispatched.into_iter().chain(events)) {
            self.emit(LocalEvent::Recorded { seq, event });
        }
        result
    }
}

impl Turn {
    fn ended(&self, error: Option<String>, interrupted: bool) -> WbEvent {
        let status = if interrupted || self.stopping {
            TurnStatus::Interrupted
        } else if error.is_some() {
            TurnStatus::Error
        } else {
            TurnStatus::Completed
        };
        WbEvent::TurnEnd {
            turn_id: self.id.clone(),
            status,
            cost_usd: None,
            duration_ms: self.started.elapsed().as_millis() as u64,
            error,
            cursor: None,
        }
    }
}

fn approval_resolved(request_id: String, decision: Decision) -> WbEvent {
    WbEvent::ApprovalResolved {
        request_id,
        decision,
        message: None,
    }
}
