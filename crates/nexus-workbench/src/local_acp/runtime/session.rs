use std::{os::fd::AsFd, path::Path, sync::Arc, time::Duration};

use tokio::{
    io::{AsyncWriteExt, BufReader, Interest},
    net::unix::pipe::Sender,
    process::{Child, ChildStdin},
    sync::{broadcast, mpsc, watch},
    time::{Instant, sleep_until, timeout, timeout_at},
};

use super::{Approvals, Control, Decision, LocalEvent, LocalProcess, StartLocal};
use crate::{
    Result, Workbench, acp,
    acp_profile::Profiles,
    driver::{self, Out, Protocol, Say},
    event::{PermissionMode, WbEvent},
    lines::{LineEnding, Lines},
    local_acp::{AccessError, Run, Start, spawn, tool_grant},
    now_ms, process,
};
use uuid::Uuid;

mod dispatch;
pub(crate) use dispatch::DispatchedApproval;

mod turns;
use turns::Turns;

type LiveResult<T> = std::result::Result<T, AccessError>;

const STARTUP: Duration = Duration::from_secs(15);
const WRITE: Duration = Duration::from_secs(2);
const OUTPUT_BURST: usize = 16;

enum Input {
    Decision(Decision),
    Prompt(String),
}

pub(super) fn launch(
    wb: &Workbench,
    request: StartLocal<'_>,
    profiles: &mut Profiles,
    cwd: &Path,
) -> Result<LocalProcess> {
    let runtime = tokio::runtime::Handle::try_current().map_err(|_| "Local ACP requires the Desktop runtime.")?;
    let epoch = wb.inner.custom_processes.state().epoch;
    let history = wb.custom_acp_history();
    let (start, target) = history.plan_launch(request, profiles)?;
    let (stop, stopping) = watch::channel(false);
    let setup = tool_grant::Pending::prepare(wb, &start, &target.project_id, cwd, stopping.clone())?;
    let cwd = setup.cwd().unwrap_or(cwd);
    let spec = spawn::spawn_spec(&start, cwd)?;
    let protected = match setup.pinned_cwd() {
        Some(cwd) => wb
            .inner
            .host
            .protect_local_acp_grant(&spec, cwd.identity().map_err(|error| error.to_string())?)?,
        None => wb.inner.host.protect_local_acp(&spec)?,
    };
    let mut driver = local_driver(&start, cwd)?;
    setup.revalidate_paths()?;
    history.launch(&start, target, |store, run| {
        setup.revalidate(wb, store)?;
        let id = run.id().to_owned();
        let key = Uuid::new_v4();
        let (prompts, pending_prompts) = mpsc::channel(32);
        let (decisions, pending_decisions) = mpsc::channel(32);
        let (interrupt, interrupting) = watch::channel(());
        let (ended, done) = watch::channel(None);
        let (output, events) = broadcast::channel(128);
        let approvals = Arc::new(Approvals::default());
        let control = Control {
            prompts,
            decisions,
            approvals: approvals.clone(),
            stop,
            interrupt,
            done,
        };
        let child = start.profile.while_approved(|| {
            history
                .with_run_owner(&run, || {
                    let mut state = wb.inner.custom_processes.state();
                    if state.epoch != epoch {
                        return Err("The local ACP launch was stopped. Start the session again.".into());
                    }
                    let child = spawn::spawn(&protected, setup.pinned_cwd())
                        .map_err(|error| format!("Could not start the local ACP agent: {error}"))?;
                    state.running.insert(key, control.clone());
                    Ok(child)
                })
                .map_err(AccessError::message)?
        })?;
        let run = Arc::new(run);
        let mut tool_notice = None;
        match setup {
            tool_grant::Setup::Off => (),
            tool_grant::Setup::Disabled { reason, .. } => tool_notice = Some(reason),
            tool_grant::Setup::Granted {
                mut pending,
                memory_notice,
                ..
            } => {
                tool_notice = memory_notice;
                pending.bind_run(run.clone());
                driver.local_tools(pending);
            }
        }

        let wb = wb.clone();
        runtime.spawn(async move {
            let turns = Turns::new(&wb, &run, &output, &approvals);
            let result = Session {
                driver,
                turns,
                tool_notice,
            }
            .run(child, pending_prompts, pending_decisions, stopping, interrupting)
            .await;
            wb.inner.custom_processes.state().running.remove(&key);
            drop(wb);
            ended.send_replace(Some(result));
        });
        Ok(LocalProcess { id, control, events })
    })
}

fn local_driver(start: &Start<'_>, cwd: &Path) -> Result<acp::Driver> {
    Ok(acp::Driver::new(
        &driver::Start {
            mode: PermissionMode::Default,
            model: None,
            effort: None,
            fast: false,
            native_id: start.native_id().unwrap_or_default(),
            resume: start.native_id().is_some(),
            fork: false,
            cwd: cwd.to_str().ok_or("Choose a UTF-8 project folder.")?,
            rewind: None,
            rewind_required: false,
            instructions: None,
            prompt: None,
            name: None,
        },
        acp::Profile::generic(start.name().to_owned()),
    ))
}

struct Session<'a> {
    driver: acp::Driver,
    turns: Turns<'a>,
    tool_notice: Option<&'static str>,
}

impl Session<'_> {
    async fn run(
        mut self,
        mut child: Child,
        mut prompts: mpsc::Receiver<String>,
        mut decisions: mpsc::Receiver<Decision>,
        mut stopping: watch::Receiver<bool>,
        mut interrupting: watch::Receiver<()>,
    ) -> Result<()> {
        let pid = child.id();
        let mut stdin = child.stdin.take().expect("piped ACP input");
        let stdout = child.stdout.take().expect("piped ACP output");
        let mut lines = Lines::strict(BufReader::new(stdout), 1024 * 1024, "The local ACP agent");
        let mut buffer = Vec::new();
        let mut deadline = Some(Instant::now() + STARTUP);
        let mut exit_status = None;
        let mut input_closed = false;
        let mut read = true;
        let mut output_burst = 0usize;
        // Linux reports a pipe with no readers as an error on its write end. Watch it
        // without writing, so an idle peer cannot keep a grant after closing stdin.
        let input_watch = self
            .driver
            .pending_local_tools()
            .then(|| stdin.as_fd().try_clone_to_owned().and_then(Sender::from_owned_fd))
            .transpose();
        let mut opening = Some(self.driver.open());
        let mut tool_notice = self.tool_notice.take();

        let result = loop {
            let result = async {
                let input_watch = input_watch.as_ref().map_err(|error| {
                    format!("Could not watch the local ACP input pipe: {error}")
                })?;
                if let Some(opening) = opening.take() {
                    if *stopping.borrow() {
                        return Ok(());
                    }
                    if let Some(reason) = tool_notice.take() {
                        self.turns.event(WbEvent::Notice { text: format!("{reason} {}", tool_grant::RESTART) })?;
                    }
                    if self.apply(opening, &mut stdin).await? {
                        return Err("The local ACP agent refused to start.".into());
                    }
                }
                loop {
                    let draining = exit_status.is_some() || input_closed;
                    let can_decide = !draining && read;
                    let can_prompt = self.turns.bound && self.turns.active.is_none() && can_decide;
                    if can_prompt {
                        deadline = None;
                    }

                    let input_ready = output_burst >= OUTPUT_BURST
                        && (can_decide && !decisions.is_empty() || can_prompt && !prompts.is_empty());
                    let input = tokio::select! {
                        biased;
                        _ = stopping.changed(), if !draining => {
                            self.driver.revoke_local_tools();
                            if can_decide && self.turns.active.is_some() {
                                let out = self.driver.say(Say::Interrupt { request: String::new() });
                                // Finish expires approvals in the same transaction as the interrupted turn.
                                let replies = out.into_iter().filter(|item| matches!(item, Out::Reply(_))).collect();
                                self.apply(replies, &mut stdin).await?;
                            }
                            return Ok(());
                        }
                        _ = until(deadline) => {
                            if let Some(status) = exit_status {
                                return Err(exit_failure(status, self.turns.bound).into());
                            }
                            if input_closed {
                                return Err(AccessError::PeerInputClosed);
                            }
                            return Err(if !read {
                                "The local ACP agent closed its output."
                            } else if self.turns.bound {
                                "The local ACP agent did not stop the turn."
                            } else {
                                "The local ACP agent did not open a session in time."
                            }.into());
                        }
                        exit = child.wait(), if exit_status.is_none() => {
                            self.driver.revoke_local_tools();
                            let status = exit.map_err(|error| error.to_string())?;
                            exit_status = Some(status);
                            prompts.close();
                            decisions.close();
                            self.turns.close_approvals();
                            process::end_leftovers(pid);
                            deadline = Some(Instant::now() + process::DRAIN);
                            if !read && (!status.success() || !self.turns.bound || self.turns.active.is_some()) {
                                return Err(exit_failure(status, self.turns.bound).into());
                            }
                            if !read {
                                return Ok(());
                            }
                            continue;
                        }
                        closed = async {
                            match input_watch {
                                Some(pipe) => pipe.ready(Interest::ERROR).await,
                                None => std::future::pending().await,
                            }
                        }, if !draining && read => {
                            closed.map_err(|error| error.to_string())?;
                            return Err(AccessError::PeerInputClosed);
                        }
                        _ = interrupting.changed(), if can_decide => {
                            if let Some(say) = self.turns.interrupt(&mut deadline) {
                                let out = self.driver.say(say);
                                if self.apply(out, &mut stdin).await? {
                                    return Err("The local ACP agent closed the session.".into());
                                }
                            }
                            continue;
                        }
                        _ = std::future::ready(()), if input_ready => {
                            // Only the actor reads these queues. A ready item stays queued until it takes it.
                            if let Ok(vote) = decisions.try_recv() {
                                Some(Input::Decision(vote))
                            } else if can_prompt {
                                prompts.try_recv().ok().map(Input::Prompt)
                            } else {
                                None
                            }
                        }
                        line = lines.next_ending(&mut buffer), if read => {
                            match line.map_err(|error| error.to_string())? {
                                LineEnding::Eof => {
                                    self.driver.revoke_local_tools();
                                    read = false;
                                    prompts.close();
                                    decisions.close();
                                    self.turns.close_approvals();
                                    if !buffer.is_empty() {
                                        let text = std::str::from_utf8(&buffer).map_err(|_| "Local ACP requires UTF-8 output.")?;
                                        // A final fragment can complete text already on screen. It cannot open
                                        // a session, publish an approval, finish a turn, or write to the peer.
                                        self.turns.retain_pending_text(self.driver.read_after_exit(text));
                                        buffer.clear();
                                    }
                                    self.driver.finish_local_redaction();
                                    if let Some(status) = exit_status {
                                        return if status.success() && self.turns.bound && self.turns.active.is_none() {
                                            Ok(())
                                        } else {
                                            Err(exit_failure(status, self.turns.bound).into())
                                        };
                                    }
                                    if !input_closed {
                                        deadline = Some(Instant::now() + process::DRAIN);
                                    }
                                }
                                LineEnding::Newline => {
                                    if *stopping.borrow() && !draining {
                                        return Ok(());
                                    }
                                    let text = std::str::from_utf8(&buffer).map_err(|_| "Local ACP requires UTF-8 output.")?;
                                    if self.driver.pending_local_tools() && child.try_wait().map_err(|error| error.to_string())?.is_some() {
                                        self.driver.revoke_local_tools();
                                    }
                                    let out = if draining {
                                        self.driver.read_after_exit(text)
                                    } else {
                                        self.driver.read(text)
                                    };
                                    buffer.clear();
                                    if draining {
                                        self.drain(out)?;
                                    } else if self.apply(out, &mut stdin).await? {
                                        return Err("The local ACP agent closed the session.".into());
                                    }
                                    output_burst = (output_burst + 1).min(OUTPUT_BURST);
                                }
                            }
                            continue;
                        }
                        decision = decisions.recv(), if can_decide => decision.map(Input::Decision),
                        text = prompts.recv(), if can_prompt => text.map(Input::Prompt),
                    };
                    let Some(input) = input else { return Ok(()); };
                    if *stopping.borrow() {
                        return Ok(());
                    }
                    output_burst = 0;
                    match input {
                        Input::Decision(vote) => {
                            let Some(driver_id) = self.turns.reserved_driver_id(&vote.request_id).map(str::to_owned) else {
                                continue;
                            };
                            let allow = vote.allow;
                            let Some(line) = self.driver.local_approval_reply(&driver_id, allow) else {
                                self.turns.expire(driver_id)?;
                                continue;
                            };
                            let mut reply = dispatch::Reply::default();
                            // Leave the actor's interrupt notification unread until it can cancel the turn.
                            let mut interrupt = interrupting.clone();
                            let sent = tokio::select! {
                                biased;
                                _ = stopping.changed() => return Ok(()),
                                _ = interrupt.changed() => None,
                                sent = reply.dispatch(&mut stdin, (self.turns.wb, self.turns.run, self.turns.approvals), vote, &line) => sent?,
                            };
                            if let Some(dispatched) = sent {
                                let say = if allow {
                                    Say::Allow {
                                        request_id: driver_id.clone(),
                                        input: serde_json::Value::Null,
                                        answers: None,
                                        remember: None,
                                    }
                                } else {
                                    Say::Deny { request_id: driver_id.clone(), message: None }
                                };
                                self.driver.say(say);
                                self.turns.decide(&driver_id, dispatched)?;
                            } else if reply.started() {
                                // A partial JSON frame cannot be followed by another message.
                                return Ok(());
                            }
                        }
                        Input::Prompt(text) => {
                            self.turns.begin(&text)?;
                            let out = self.driver.say(Say::User { text, images: Vec::new() });
                            if self.apply(out, &mut stdin).await? {
                                return Err("The local ACP agent closed the session.".into());
                            }
                        }
                    }
                }
            }
            .await;
            match result {
                Err(AccessError::PeerInputClosed) if !input_closed => {
                    // Any write can lose the input pipe before the peer closes stdout.
                    self.driver.revoke_local_tools();
                    input_closed = true;
                    prompts.close();
                    decisions.close();
                    self.turns.close_approvals();
                    deadline = Some(Instant::now() + process::DRAIN);
                }
                result => break result,
            }
        };

        prompts.close();
        decisions.close();
        self.turns.close_approvals();

        self.driver.revoke_local_tools();
        // A pending turn may have a descendant holding its stdout or private pipes.
        // Signal the group before dropping stdin so the peer cannot leave it running.
        let cleanup = if exit_status.is_some() {
            Ok(())
        } else {
            stop_group(&mut child, pid).await
        };
        drop(input_watch);
        drop(stdin);
        let reaped = cleanup.is_ok();
        let result = result.or_else(AccessError::process_result).and(cleanup);
        self.turns.retain_pending_text(self.driver.end_text());
        self.turns.end(result, reaped)
    }

    fn drain(&mut self, output: impl IntoIterator<Item = Out>) -> LiveResult<()> {
        let mut output = output.into_iter();
        while let Some(item) = output.next() {
            let result = match item {
                Out::Event(event) if !matches!(event, WbEvent::Approval { .. }) => self.turns.event(event),
                Out::Result { error, interrupted, .. } => self.turns.complete(error, interrupted),
                Out::Cancelled { request_id } => self.turns.expire(request_id),
                _ => Ok(()),
            };
            match result {
                Ok(()) => {}
                Err(AccessError::Owner(_)) => {
                    // Retain this frame and keep reading the old process until EOF.
                    self.turns.retain_pending_text(output);
                    return Ok(());
                }
                Err(error) => {
                    self.turns.retain_pending_text(output);
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    async fn apply(&mut self, output: Vec<Out>, stdin: &mut ChildStdin) -> LiveResult<bool> {
        for item in &output {
            match item {
                Out::Cancelled { request_id } | Out::Event(WbEvent::Approval { request_id, .. }) => {
                    self.turns.revoke(request_id);
                }
                Out::Close => self.turns.close_approvals(),
                _ => {}
            }
        }
        let mut output = output.into_iter();
        while let Some(out) = output.next() {
            match self.apply_one(out, stdin).await {
                Ok(false) => {}
                Err(AccessError::PeerInputClosed) => {
                    // A failed reply only closes input. Apply this frame's remaining history
                    // events before reading later frames in the no-write drain.
                    self.driver.revoke_local_tools();
                    self.turns.close_approvals();
                    self.drain(output)?;
                    return Err(AccessError::PeerInputClosed);
                }
                result => {
                    self.turns.retain_pending_text(output);
                    return result;
                }
            }
        }
        Ok(false)
    }

    async fn apply_one(&mut self, out: Out, stdin: &mut ChildStdin) -> LiveResult<bool> {
        match out {
            Out::Reply(mut line) => {
                line.push('\n');
                timeout(WRITE, stdin.write_all(line.as_bytes()))
                    .await
                    .map_err(|_| "The local ACP agent stopped reading input.")?
                    .map_err(AccessError::from)?;
            }
            Out::Close => return Ok(true),
            Out::Init { native_id, model, .. } => self.turns.bind(native_id, model)?,
            Out::Event(event) => self.turns.event(event)?,
            Out::Delta { id, text, parent } if self.turns.active.is_some() => {
                self.turns.emit(LocalEvent::Delta { id, text, parent })
            }
            Out::Result { error, interrupted, .. } => self.turns.complete(error, interrupted)?,
            Out::Cancelled { request_id } => self.turns.expire(request_id)?,
            _ => {}
        }
        Ok(false)
    }
}

fn exit_failure(status: std::process::ExitStatus, bound: bool) -> String {
    if bound {
        format!("The local ACP agent exited ({status}).")
    } else {
        format!("The local ACP agent exited before opening a session ({status}).")
    }
}

async fn until(deadline: Option<Instant>) {
    if let Some(deadline) = deadline {
        sleep_until(deadline).await;
    } else {
        std::future::pending().await
    }
}

async fn stop_group(child: &mut Child, pid: Option<u32>) -> Result<()> {
    process::terminate(pid);
    match timeout_at(Instant::now() + process::TERM_GRACE, child.wait()).await {
        Ok(status) => status.map_err(|error| error.to_string())?,
        Err(_) => {
            process::kill(pid);
            child.wait().await.map_err(|error| error.to_string())?
        }
    };
    process::end_leftovers(pid);
    Ok(())
}

#[cfg(test)]
mod tests;
