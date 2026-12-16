//! A signed-in board, scoped to the open account and the lifetime of the view.
mod composer;
mod conversations;
mod download;
mod feed;
mod link;
mod view;

#[cfg(test)]
mod live_tests;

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
    intro_key: String,
    people: std::collections::BTreeMap<String, String>,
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

/// Only send the current person's credential to their configured workspace.
fn workspace_matches(url: &str, org: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| {
        let path = u.path().strip_suffix('/').unwrap_or(u.path());
        !org.is_empty()
            && path.strip_prefix("/w/") == Some(org)
            && u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none()
            && (u.scheme() == "https"
                || (u.scheme() == "http" && matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))))
    })
}

impl ChannelsOpen {
    fn target(workspace: &Workspace, cx: &App) -> Option<(AccountGateway, String)> {
        let url = crate::services::config::board_url()?;
        let account = workspace.org_scope.account(cx)?;
        account.user_id.as_ref()?;
        let gateway = workspace.account_gateway()?;
        if let Some(configured) = crate::services::config::gateway_url()
            && configured.trim_end_matches('/') != gateway.url().trim_end_matches('/')
        {
            return None;
        }
        workspace_matches(&url, account.org_id.as_deref()?).then_some((gateway, url))
    }

    pub(super) fn available(workspace: &Workspace, cx: &App) -> bool {
        Self::target(workspace, cx).is_some()
    }

    pub(super) fn open(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
        let session = (|| {
            let (gateway, url) = Self::target(workspace, cx)?;
            let account = workspace.org_scope.account(cx)?;
            let actor = format!("nexus:user:{}", account.user_id.as_ref()?);
            let client = gateway.live_client()?;
            let board = Board::new(&url, client.options().api_key.clone()?).ok()?;
            Some(Session {
                gateway,
                board,
                name: account.org_name.clone(),
                intro_key: format!("{url} {actor}"),
                people: workspace
                    .team_live(cx)
                    .members
                    .into_iter()
                    .filter(|person| Some(&person.user_id) != account.user_id.as_ref())
                    .map(|person| {
                        let label = person.name.or(person.email).unwrap_or_else(|| person.user_id.clone());
                        (person.user_id, label)
                    })
                    .collect(),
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
    link: link::Settings,
    conversations: conversations::Panel,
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
    download: Option<download::Download>,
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
            link: link::Settings::default(),
            conversations: conversations::Panel::new(window, cx),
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
            download: None,
        };
        if let Some(board) = this.board() {
            this.metadata(board, cx);
            this.link_action(link::Action::Inspect, window, cx);
            this.reload_directory(window, cx);
        }
        this
    }

    fn metadata(&mut self, board: Board, cx: &mut Context<Self>) {
        let metadata = runtime().spawn(async move { tokio::join!(board.slack_channels(), board.slack_emoji()) });
        self._metadata = Some(cx.spawn(async move |this, cx| {
            let Ok((channels, emoji)) = metadata.await else { return };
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
        }));
    }

    fn board(&self) -> Option<Board> {
        self.session
            .as_ref()
            .filter(|s| s.gateway.current())
            .map(|s| s.board.clone())
    }

    fn navigate(&mut self, destination: Destination, window: &mut Window, cx: &mut Context<Self>) {
        self.change_panel(None, window, cx);
        if self.writing.is_some() || destination == self.destination {
            return;
        }
        self.select(destination, window, cx);
        self.refresh(window, cx);
    }

    fn select(&mut self, destination: Destination, window: &mut Window, cx: &mut Context<Self>) {
        self.save_draft(cx);
        if self.destination.path != destination.path {
            self.roots.clear();
            self.timeline.reset(0);
        }
        self.thread.clear();
        self.replies.reset(0);
        self.destination = destination;
        self.restore_draft(window, cx);
    }

    fn reload_directory(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing.is_some() {
            return;
        }
        self.change_panel(None, window, cx);
        let preferred = self.destination.clone();
        self.select(Destination::default(), window, cx);
        self.load(feed::Load::Directory(preferred), window, cx);
    }

    fn set_directory(
        &mut self,
        list: feed::Directory,
        selected: Destination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.directory.channels = list.channels;
        self.directory.rooms = list.rooms;
        self.select(selected, window, cx);
        self.loading = self.destination.path.is_some();
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.destination.path.is_some() {
            self.load(feed::Load::Messages(self.destination.clone()), window, cx);
        } else {
            self.reload_directory(window, cx);
        }
    }

    fn load(&mut self, load: feed::Load, window: &mut Window, cx: &mut Context<Self>) {
        let Some(board) = self.board() else { return };
        self.loading = true;
        self.problem = None;
        let (tx, mut rx) = tokio::sync::mpsc::channel(2);
        runtime().spawn(feed::run(board, load, tx));
        self.feed = Some(cx.spawn_in(window, async move |this, cx| {
            while let Some(update) = rx.recv().await {
                if this
                    .update_in(cx, |this, window, cx| {
                        match update {
                            feed::Update::Directory(channels, selected) => {
                                this.set_directory(channels, selected, window, cx);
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
fn init_test_window(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::pages::Theme(crate::palette::Palette::for_choice(
            crate::palette::ThemeChoice::Dark,
            gpui_kit::WindowAppearance::Dark,
        )));
    });
}

#[cfg(test)]
mod tests {
    use super::{Channels, Destination, workspace_matches};
    use gpui_kit::TestAppContext;

    #[gpui_kit::test]
    fn reloading_keeps_each_draft_with_its_destination(cx: &mut TestAppContext) {
        super::init_test_window(cx);
        let (board, cx) = cx.add_window_view(|window, cx| Channels::new(None, window, cx));
        board.update_in(cx, |board, window, cx| {
            let channel = Destination {
                path: Some("general".into()),
                root: None,
            };
            let thread = Destination {
                root: Some("7".into()),
                ..channel.clone()
            };
            board.navigate(channel.clone(), window, cx);
            board.input.update(cx, |input, cx| input.set_value("post", window, cx));
            board.navigate(thread.clone(), window, cx);
            board.input.update(cx, |input, cx| input.set_value("reply", window, cx));
            board.reload_directory(window, cx);
            let channels = vec![nexus_board_client::Channel {
                path: "general".into(),
                messages: None,
                threads: None,
            }];
            board.set_directory(
                super::feed::Directory {
                    channels,
                    ..Default::default()
                },
                thread,
                window,
                cx,
            );
            assert_eq!(board.input.read(cx).value().to_string(), "reply");
            board.navigate(channel, window, cx);
            assert_eq!(board.input.read(cx).value().to_string(), "post");
            assert_eq!(board.drafts.len(), 1);
        });
    }

    #[test]
    fn board_requires_the_signed_in_workspace_and_a_trusted_transport() {
        assert!(workspace_matches("http://127.0.0.1:8080/w/test", "test"));
        assert!(workspace_matches("https://board.example/w/acme/", "acme"));
        assert!(!workspace_matches("https://board.example/w/", ""));
        for url in [
            "https://board.example/w/another",
            "https://board.example/w/acme/extra",
            "https://board.example/w/acme?query",
            "https://board.example/w/acme#fragment",
            "http://board.example/w/acme",
            "http://localhost.example/w/acme",
            "file:///w/acme",
            "https://name:password@host/w/acme",
        ] {
            assert!(!workspace_matches(url, "acme"), "{url}");
        }
    }
}
