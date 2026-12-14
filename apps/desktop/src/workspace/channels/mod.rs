//! A signed-in board, scoped to the open account and the lifetime of the view.
mod composer;
mod feed;
mod view;

use super::{
    Workspace,
    gateway_access::AccountGateway,
    overlay::{Overlay, OverlaySlot},
};
use crate::services::runtime::runtime;
use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::{prelude::*, *};
use nexus_board_client::{Board, Message, ThreadSummary};
use std::collections::HashMap;

pub(super) struct ChannelsOpen {
    entity: Entity<Channels>,
    _events: Subscription,
}

struct Close;
impl EventEmitter<Close> for Channels {}

struct Session {
    gateway: AccountGateway,
    board: Board,
    name: String,
    actor: String,
}

impl ChannelsOpen {
    fn new(session: Option<Session>, window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let entity = cx.new(|cx| Channels::new(session, window, cx));
        let events = cx.subscribe(&entity, |this, _, _: &Close, cx| {
            this.overlay.close_channels();
            cx.notify();
        });
        Self {
            entity,
            _events: events,
        }
    }
    #[cfg(test)]
    pub(super) fn sample(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        Self::new(None, window, cx)
    }
}

fn trusted_transport(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| {
        u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none()
            && (u.scheme() == "https"
                || (u.scheme() == "http" && matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))))
    })
}

impl ChannelsOpen {
    pub(super) fn open(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
        let session = (|| {
            let url = crate::services::config::board_url().filter(|url| trusted_transport(url))?;
            let account = workspace.org_scope.account(cx)?;
            let actor = format!("nexus:user:{}", account.user_id.as_ref()?);
            let gateway = workspace.account_gateway()?;
            let board = gateway.board(&url)?;
            Some(Session {
                gateway,
                board,
                name: account.org_name.clone(),
                actor,
            })
        })();
        let open = ChannelsOpen::new(session, window, cx);
        workspace.open_overlay(Overlay::Channels(open));
        cx.notify();
    }
    pub(super) fn element(&self) -> AnyElement {
        deferred(self.entity.clone()).with_priority(3).into_any_element()
    }
}

#[derive(Default, Clone, PartialEq, Eq, Hash)]
struct Destination {
    path: Option<String>,
    root: Option<String>,
}

struct Channels {
    session: Option<Session>,
    directory: feed::Directory,
    destination: Destination,
    roots: Vec<ThreadSummary>,
    thread: Vec<Message>,
    timeline: ListState,
    replies: ListState,
    input: Entity<TextareaState>,
    _typing: Subscription,
    drafts: HashMap<Destination, composer::Draft>,
    editor: composer::Editor,
    loading: bool,
    problem: Option<String>,
    _metadata: Option<Task<()>>,
    feed: Option<Task<()>>,
    writing: Option<Task<()>>,
}

impl Channels {
    fn new(session: Option<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(3)
                .submit_on_enter(true)
                .placeholder("Write a message")
        });
        let typing = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { shift: false, .. } = event {
                this.send(window, cx)
            }
        });
        let mut this = Self {
            session,
            directory: Default::default(),
            destination: Default::default(),
            roots: vec![],
            thread: vec![],
            timeline: ListState::new(0, ListAlignment::Bottom, px(500.)),
            replies: ListState::new(0, ListAlignment::Bottom, px(500.)),
            input,
            _typing: typing,
            drafts: Default::default(),
            editor: Default::default(),
            loading: false,
            problem: None,
            _metadata: None,
            feed: None,
            writing: None,
        };
        if let Some(session) = &this.session {
            let board = session.board.clone();
            let metadata = runtime().spawn(async move { tokio::join!(board.slack_channels(), board.slack_emoji()) });
            this._metadata = Some(cx.spawn(async move |this, cx| {
                if let Ok((channels, emoji)) = metadata.await {
                    if this
                        .update(cx, |this, cx| {
                            this.directory.slack = channels.ok();
                            this.directory.emoji = emoji.unwrap_or_default();
                            cx.notify();
                        })
                        .is_err()
                    {
                        log::debug!("Board closed during metadata load");
                    }
                }
            }));
            this.refresh(cx);
        }
        this
    }

    fn board(&self) -> Option<Board> {
        self.session
            .as_ref()
            .filter(|s| s.gateway.current())
            .map(|s| s.board.clone())
    }

    fn navigate(&mut self, destination: Destination, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing.is_some() || destination == self.destination {
            return;
        }
        self.save_draft(cx);
        if self.destination.path != destination.path {
            self.roots.clear();
            self.timeline.reset(0);
        }
        self.thread.clear();
        self.replies.reset(0);
        self.destination = destination;
        self.restore_draft(window, cx);
        self.refresh(cx);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(board) = self.board() else { return };
        self.loading = true;
        self.problem = None;
        let (tx, mut rx) = tokio::sync::mpsc::channel(2);
        runtime().spawn(feed::run(
            board,
            self.destination.path.clone(),
            self.destination.root.clone(),
            tx,
        ));
        self.feed = Some(cx.spawn(async move |this, cx| {
            while let Some(update) = rx.recv().await {
                if this
                    .update(cx, |this, cx| {
                        match update {
                            feed::Update::Directory(data) => {
                                this.destination.path = data.channels.first().map(|c| c.path.clone());
                                this.directory.channels = data.channels;
                                this.loading = this.destination.path.is_some();
                            }
                            feed::Update::Snapshot(roots, replies) => {
                                this.loading = false;
                                this.problem = None;
                                if this.roots != roots {
                                    this.timeline.reset(roots.len());
                                    this.roots = roots;
                                }
                                if this.thread != replies {
                                    this.replies.reset(replies.len());
                                    this.thread = replies;
                                }
                            }
                            feed::Update::Failed(e) => {
                                this.loading = false;
                                this.problem = Some(e.to_string());
                                if matches!(
                                    e,
                                    nexus_board_client::Error::Forbidden(_)
                                        | nexus_board_client::Error::Unauthorized(_)
                                        | nexus_board_client::Error::NotFound(_)
                                ) {
                                    this.roots.clear();
                                    this.thread.clear();
                                    this.timeline.reset(0);
                                    this.replies.reset(0);
                                }
                            }
                        }
                        cx.notify()
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_send_bearer_over_cleartext_network() {
        assert!(trusted_transport("http://127.0.0.1:8080/w/test"));
        assert!(trusted_transport("https://board.example/w/acme"));
        for url in [
            "http://board.example",
            "http://localhost.example",
            "file:///x",
            "https://name:password@host/",
        ] {
            assert!(!trusted_transport(url));
        }
    }
}
