//! Account-scoped Slack settings. Only an explicit click can start an authorization.
mod settings_view;
use super::*;
use nexus_board_client::{Error, SlackAttempt, SlackLink};
use std::time::Duration;

#[derive(Default)]
pub(super) struct Settings {
    pub expanded: bool,
    pub(super) status: Option<SlackLink>,
    problem: Option<&'static str>,
    busy: Option<Progress>,
    job: Option<Task<()>>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    Inspect,
    Connect,
    Disconnect,
    Retry,
}

#[derive(Clone, Copy, PartialEq)]
enum Progress {
    Checking,
    Starting,
    Waiting,
    Disconnecting,
}

impl Progress {
    fn label(self) -> &'static str {
        match self {
            Self::Checking => "Checking Slack connection…",
            Self::Starting => "Opening Slack…",
            Self::Waiting => "Finish connecting in your browser.",
            Self::Disconnecting => "Disconnecting Slack…",
        }
    }
}

impl Channels {
    fn dismiss_intro(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = &self.session {
            crate::paths::dismiss_slack_intro(&session.intro_key);
        }
        self.link.expanded = false;
        cx.notify();
    }

    pub(super) fn link_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.session.as_ref().filter(|s| s.gateway.current()) else {
            return;
        };
        if action == Action::Inspect {
            self.link.expanded = !crate::paths::slack_intro_dismissed(&session.intro_key);
        }
        let gateway = session.gateway.clone();
        let board = session.board.clone();
        self.link.problem = None;
        self.link.busy = Some(match action {
            Action::Inspect | Action::Retry => Progress::Checking,
            Action::Connect => Progress::Starting,
            Action::Disconnect => Progress::Disconnecting,
        });
        cx.notify();
        self.link.job = Some(cx.spawn_in(window, async move |this, cx| {
            let mut problem = None;
            let mut result = match action {
                Action::Inspect | Action::Retry => runtime().spawn(async move { board.slack_link().await }).await,
                Action::Disconnect => runtime().spawn(async move { board.disconnect_slack().await }).await,
                Action::Connect => {
                    let client = board.clone();
                    let started = runtime()
                        .spawn(async move { client.start_slack_link_with_session_access().await })
                        .await;
                    match started {
                        Ok(Ok(attempt)) => {
                            if !gateway.current() {
                                return;
                            }
                            if this
                                .update_in(cx, |view, _, cx| {
                                    view.link.busy = Some(Progress::Waiting);
                                    cx.open_url(attempt.authorize_url());
                                    cx.notify();
                                })
                                .is_err()
                            {
                                return;
                            }
                            poll(board, attempt, &gateway, cx).await
                        }
                        Ok(Err(error)) => Ok(Err(error)),
                        Err(join) => Err(join),
                    }
                }
            };
            if !gateway.current() {
                return;
            }
            // Completion or unlink may already have committed before a lost response.
            if matches!(action, Action::Connect | Action::Disconnect) && !matches!(result, Ok(Ok(_))) {
                problem = Some(if action == Action::Connect {
                    "Slack authorization did not finish. Use your Nexus email and try again."
                } else {
                    "Could not finish disconnecting. Try again."
                });
                let Some(client) = this.update_in(cx, |view, _, _| view.board()).ok().flatten() else {
                    return;
                };
                result = runtime().spawn(async move { client.slack_link().await }).await;
            }
            if !gateway.current() {
                return;
            }
            if this
                .update_in(cx, |view, window, cx| {
                    view.link.busy = None;
                    match result {
                        Ok(Ok(state)) => {
                            let finished = (action == Action::Connect && state.linked)
                                || (action == Action::Disconnect && !state.linked && !state.unlinking);
                            let intro = action == Action::Inspect
                                && !state.linked
                                && view
                                    .session
                                    .as_ref()
                                    .is_some_and(|s| !crate::paths::slack_intro_dismissed(&s.intro_key));
                            view.link.expanded = intro || state.unlinking || (problem.is_some() && !finished);
                            view.link.problem = problem.filter(|_| !finished);
                            view.link.status = Some(state);
                            if matches!(action, Action::Connect | Action::Disconnect | Action::Retry)
                                && view.writing.is_none()
                            {
                                if finished {
                                    view.dismiss_intro(cx);
                                }
                                view.reload_after_link(window, cx);
                            }
                        }
                        Ok(Err(Error::NotFound(_))) => {
                            view.link.status = None;
                            view.link.expanded = false;
                        }
                        _ => {
                            view.link.status = None;
                            view.link.problem = Some("Could not check Slack. Retry when your connection returns.");
                            if action == Action::Disconnect {
                                view.reload_after_link(window, cx);
                            }
                        }
                    }
                    cx.notify();
                })
                .is_err()
            {
                log::debug!("Board closed during Slack settings update");
            }
        }));
    }

    fn reload_after_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Drop the old private timeline before loading permissions and channels again.
        self.feed = None;
        self.directory = Default::default();
        if let Some(board) = self.board() {
            self.metadata(board, cx);
        }
        self.reload_directory(window, cx);
    }
}

async fn poll(
    board: Board,
    mut attempt: SlackAttempt,
    gateway: &AccountGateway,
    cx: &AsyncApp,
) -> Result<nexus_board_client::Result<SlackLink>, tokio::task::JoinError> {
    let mut delay = 1;
    let deadline = std::time::Instant::now() + Duration::from_secs(600);
    loop {
        cx.background_executor()
            .timer(crate::wakeups::pace(Duration::from_secs(delay), cx))
            .await;
        if !gateway.current() || std::time::Instant::now() >= deadline {
            return Ok(Err(Error::Transport("Authorization expired".into())));
        }
        let client = board.clone();
        let (result, pending) = runtime()
            .spawn(async move { (client.complete_slack_link(&attempt).await, attempt) })
            .await?;
        match result {
            Ok(Some(link)) => return Ok(Ok(link)),
            Err(error) => return Ok(Err(error)),
            Ok(None) => {
                attempt = pending;
                delay = (delay * 2).min(8);
            }
        }
    }
}
