//! A signed-in board, scoped to the open account and the lifetime of the view.
mod composer;
mod conversations;
mod download;
mod feed;
mod groups;
mod link;
mod mentions;
mod nexus;
mod position;
mod sessions;
mod view;

#[cfg(test)]
mod live_tests;

use super::{Workspace, gateway_access::AccountGateway};
use crate::services::runtime::runtime;
use composer::{Composer, Pane};
use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::{prelude::*, *};
use nexus_board_client::{Board, Message, ThreadSummary};
use std::collections::HashMap;

#[derive(Clone)]
pub(super) struct ChannelsOpen {
    entity: Entity<Channels>,
    title: Entity<view::Region>,
    nav: Entity<view::Region>,
    _events: std::rc::Rc<Subscription>,
}

#[derive(Clone)]
enum Leave {
    Show,
    Home,
    FromMessage(String),
    OpenSession(String),
}
impl EventEmitter<Leave> for Channels {}

struct Session {
    gateway: AccountGateway,
    board: Board,
    name: String,
    own_name: String,
    agent: bool,
    actor: String,
    intro_key: String,
    people: std::collections::BTreeMap<String, String>,
    handles: std::collections::BTreeMap<String, String>,
}

impl ChannelsOpen {
    fn new(session: Option<Session>, window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let host = cx.weak_entity();
        let entity = cx.new(|cx| {
            let mut board = Channels::new(session, window, cx);
            board.host = Some(host);
            board
        });
        let title = cx.new(|cx| view::Region::new(&entity, true, cx));
        let nav = cx.new(|cx| view::Region::new(&entity, false, cx));
        let events = cx.subscribe_in(&entity, window, |this, source, destination: &Leave, window, cx| {
            if matches!(destination, Leave::Show) {
                if this.org_scope.board.as_ref().is_some_and(|open| open.entity == *source)
                    && this.org_scope.active_board().is_none()
                {
                    Self::open(this, window, cx);
                }
                return;
            }
            if this.org_scope.active_board().is_none_or(|open| open.entity != *source) {
                return;
            }
            this.org_scope.board_active = false;
            match destination {
                Leave::Home | Leave::Show => {}
                Leave::OpenSession(id) => this.open_code(id, window, cx),
                Leave::FromMessage(quote) => {
                    this.start_new_session(window, cx);
                    // The user can review the quoted context and choose the project and agent before sending.
                    this.composer.text.update(cx, |input, cx| {
                        let before = input.value().len();
                        input.set_selected_range(before..before, cx);
                        let gap = if before == 0 { "" } else { "\n\n" };
                        input.insert(format!("{gap}{quote}\n\n"), window, cx);
                        input.focus(window, cx);
                    });
                }
            }
            cx.notify();
        });
        Self {
            entity,
            nav,
            title,
            _events: std::rc::Rc::new(events),
        }
    }
}

/// Only send the current person's credential to their configured workspace.
fn workspace_matches(url: &str, org: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| {
        let path = u.path().strip_suffix('/').unwrap_or(u.path());
        !org.is_empty()
            && org
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
            && path.strip_prefix("/w/") == Some(org)
            && u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none()
            && (u.scheme() == "https"
                || (u.scheme() == "http" && matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))))
    })
}

fn resolve_board(configured: Option<String>, discovered: Option<&str>, org: &str) -> Option<String> {
    // Only a local override can opt into HTTP on loopback. Invalid overrides fail closed.
    let url = configured.or_else(|| discovered.filter(|url| url.starts_with("https://")).map(str::to_owned))?;
    workspace_matches(&url, org).then_some(url)
}

impl ChannelsOpen {
    fn target(workspace: &Workspace, cx: &App) -> Option<(AccountGateway, String)> {
        let account = workspace.org_scope.account(cx)?;
        account.user_id.as_ref()?;
        let gateway = workspace.account_gateway()?;
        if let Some(configured) = crate::services::config::gateway_url()
            && configured.trim_end_matches('/') != gateway.url().trim_end_matches('/')
        {
            return None;
        }
        let url = resolve_board(
            crate::services::config::board_url(),
            account.board_url.as_deref(),
            account.org_id.as_deref()?,
        )?;
        Some((gateway, url))
    }

    pub(super) fn available(workspace: &Workspace, cx: &App) -> bool {
        Self::target(workspace, cx).is_some()
    }

    pub(super) fn prepare(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
        if workspace.org_scope.board.is_some() {
            return;
        }
        let session = (|| {
            let (gateway, url) = Self::target(workspace, cx)?;
            let account = workspace.org_scope.account(cx)?;
            let actor = format!("nexus:user:{}", account.user_id.as_ref()?);
            let client = gateway.live_client()?;
            let board = Board::new(&url, client.options().api_key.clone()?).ok()?;
            let members = workspace.team_live(cx).members;
            Some(Session {
                gateway,
                board,
                name: account.org_name.clone(),
                own_name: account.name.clone(),
                agent: workspace.assistant_available(),
                intro_key: format!("{url} {actor}"),
                handles: members
                    .iter()
                    .filter_map(|person| {
                        let username = person.email.as_deref()?.split('@').next()?.trim();
                        (!username.is_empty()).then(|| (person.user_id.clone(), username.to_owned()))
                    })
                    .chain(account.user_id.iter().filter_map(|id| {
                        let handle = account.email.split('@').next()?.trim();
                        (!handle.is_empty()).then(|| (id.clone(), handle.to_owned()))
                    }))
                    .collect(),
                people: members
                    .into_iter()
                    .filter(|person| Some(&person.user_id) != account.user_id.as_ref())
                    .map(|person| {
                        let label = person
                            .name
                            .filter(|s| !s.trim().is_empty())
                            .or(person.email.filter(|s| !s.trim().is_empty()))
                            .unwrap_or_else(|| "Workspace member".to_owned());
                        (person.user_id, label)
                    })
                    .collect(),
                actor,
            })
        })();
        if session.is_some() {
            workspace.org_scope.board = Some(ChannelsOpen::new(session, window, cx));
            cx.notify();
        }
    }

    pub(super) fn open(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
        Self::prepare(workspace, window, cx);
        let Some(open) = workspace.org_scope.board.clone() else {
            return;
        };
        if open.entity.read(cx).board().is_none() {
            return;
        }
        workspace.close_overlay();
        workspace.org_scope.board_active = true;
        open.entity.update(cx, |this, cx| {
            if this.nexus.open {
                this.nexus.input.update(cx, |input, cx| input.focus(window, cx));
            } else if this.conversations.mode.is_none() && !this.link.expanded {
                this.focus_current(window, cx);
            }
            cx.notify();
        });
        cx.notify();
    }
    pub(super) fn element(&self) -> AnyElement {
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.entity.clone())
            .into_any_element()
    }
    pub(super) fn heading(&self) -> AnyElement {
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.title.clone())
            .into_any_element()
    }
    pub(super) fn navigation(&self) -> AnyElement {
        self.nav.clone().into_any_element()
    }

    pub(super) fn toggle_nexus(&self, window: &mut Window, cx: &mut Context<Workspace>) {
        self.entity.update(cx, |this, cx| this.toggle_nexus(window, cx));
    }

    pub(super) fn has_private_pane(&self, cx: &App) -> bool {
        let board = self.entity.read(cx);
        board.agent_available() && board.conversations.mode.is_none() && !board.link.expanded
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
    host: Option<WeakEntity<Workspace>>,
    nexus: nexus::Assistant,
    split: view::Split,
    sessions: sessions::Sessions,
    groups: groups::Groups,
    folded: std::collections::HashSet<&'static str>,
    roots: Vec<ThreadSummary>,
    thread: Vec<Message>,
    timeline: ListState,
    replies: ListState,
    channel_box: Composer,
    reply_box: Composer,
    deleting: Option<String>,
    drafts: HashMap<Destination, composer::Draft>,
    bookmarks: HashMap<Destination, position::Bookmark>,
    loading: bool,
    problem: Option<String>,
    _metadata: Option<Task<()>>,
    feed: Option<Task<()>>,
    writing: Option<Task<()>>,
    download: Option<download::Download>,
    reacting: Option<String>,
    first_new: Option<String>,
}

impl Channels {
    fn new(session: Option<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            link: link::Settings::default(),
            conversations: conversations::Panel::new(window, cx),
            groups: groups::Groups::load(session.as_ref()),
            session,
            directory: Default::default(),
            destination: Default::default(),
            host: None,
            nexus: nexus::Assistant::new(window, cx),
            split: view::Split::new(cx),
            sessions: sessions::Sessions::default(),
            folded: Default::default(),
            roots: vec![],
            thread: vec![],
            timeline: ListState::new(0, ListAlignment::Top, px(500.)),
            replies: ListState::new(0, ListAlignment::Top, px(500.)),
            channel_box: Composer::new(Pane::Channel, window, cx),
            reply_box: Composer::new(Pane::Thread, window, cx),
            deleting: None,
            drafts: Default::default(),
            bookmarks: Default::default(),
            loading: false,
            problem: None,
            _metadata: None,
            feed: None,
            writing: None,
            download: None,
            reacting: None,
            first_new: None,
        };
        this.timeline.set_follow_mode(FollowMode::Tail);
        this.replies.set_follow_mode(FollowMode::Tail);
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

    fn visible(&self, cx: &App) -> bool {
        self.host.as_ref().is_none_or(|host| {
            host.upgrade()
                .is_some_and(|owner| owner.read(cx).org_scope.active_board().is_some())
        })
    }

    fn board(&self) -> Option<Board> {
        self.session
            .as_ref()
            .filter(|s| s.gateway.current())
            .map(|s| s.board.clone())
    }

    fn leave(&mut self, destination: Leave, cx: &mut Context<Self>) {
        if self.writing.is_some() {
            return;
        }
        // Leaving Board keeps its drafts with the account. Signing out drops the entire board.
        cx.emit(destination);
    }

    fn close_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(
            Destination {
                path: self.destination.path.clone(),
                root: None,
            },
            window,
            cx,
        );
    }

    fn navigate(&mut self, destination: Destination, window: &mut Window, cx: &mut Context<Self>) {
        self.change_panel(None, window, cx);
        if self.writing.is_some() || destination == self.destination {
            return;
        }
        self.select(destination, window, cx);
        self.focus_current(window, cx);
        self.refresh(window, cx);
    }

    fn remember_position(&mut self, pane: Pane) {
        let target = self.target(pane);
        let mark = match pane {
            Pane::Channel => position::remember(&self.timeline, &self.roots),
            Pane::Thread => position::remember(&self.replies, &self.thread),
        };
        if let Some(mark) = mark {
            self.bookmarks.insert(target, mark);
        } else if !self.loading {
            self.bookmarks.remove(&target);
        }
    }

    fn select(&mut self, destination: Destination, window: &mut Window, cx: &mut Context<Self>) {
        let channel_changed = self.destination.path != destination.path;
        if self.destination.root.is_some() {
            self.remember_position(Pane::Thread);
            self.save_draft(Pane::Thread, cx);
        }
        self.nexus.select(&self.destination, &destination, window, cx);
        self.deleting = None;
        self.reacting = None;
        if channel_changed {
            self.remember_position(Pane::Channel);
            self.save_draft(Pane::Channel, cx);
            self.roots.clear();
            self.first_new = None;
            self.timeline.reset(0);
            self.timeline.set_follow_mode(FollowMode::Tail);
        }
        self.thread.clear();
        self.replies.reset(0);
        self.replies.set_follow_mode(FollowMode::Tail);
        self.destination = destination;
        if channel_changed {
            self.restore_draft(Pane::Channel, window, cx);
        }
        self.restore_draft(Pane::Thread, window, cx);
        self.lookup_session(cx);
    }

    fn reload_directory(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing.is_some() {
            return;
        }
        self.change_panel(None, window, cx);
        // Keep both the old feed and the focused editor in place until the authorized
        // directory tells us which conversation is available.
        let preferred = self.destination.clone();
        self.load_thread_target(cx);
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
        if self.destination != selected {
            self.select(selected, window, cx);
            if self.destination.path.is_some() && self.visible(cx) && self.conversations.mode.is_none() {
                self.focus_current(window, cx);
            }
        }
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
                                    if this.first_new.is_none() && !this.roots.is_empty() {
                                        this.first_new = first_incoming(
                                            &this.roots,
                                            &roots,
                                            this.session.as_ref().map(|s| s.actor.as_str()),
                                        );
                                    }
                                    position::reconcile(
                                        &this.timeline,
                                        &this.roots,
                                        &roots,
                                        this.bookmarks.get(&this.target(Pane::Channel)),
                                    );
                                    this.roots = roots;
                                }
                                if this.thread != replies {
                                    position::reconcile(
                                        &this.replies,
                                        &this.thread,
                                        &replies,
                                        this.bookmarks.get(&this.target(Pane::Thread)),
                                    );
                                    this.thread = replies;
                                    this.check_session_receipt(cx);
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

fn first_incoming(old: &[ThreadSummary], rows: &[ThreadSummary], me: Option<&str>) -> Option<String> {
    let last = &old.last()?.message.id;
    let position = rows.iter().position(|r| r.message.id == *last)?;
    rows[position + 1..]
        .iter()
        .map(|r| &r.message)
        .find(|m| Some(m.by.actor.as_str()) != me && !old.iter().any(|r| r.message.id == m.id))
        .map(|m| m.id.clone())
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
    use super::{Channels, Destination, resolve_board, workspace_matches};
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
            board
                .channel_box
                .input
                .update(cx, |input, cx| input.set_value("post", window, cx));
            board.navigate(thread.clone(), window, cx);
            board
                .reply_box
                .input
                .update(cx, |input, cx| input.set_value("reply", window, cx));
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
            assert_eq!(board.reply_box.input.read(cx).value().to_string(), "reply");
            assert_eq!(board.channel_box.input.read(cx).value().to_string(), "post");
            board.navigate(channel, window, cx);
            assert_eq!(board.channel_box.input.read(cx).value().to_string(), "post");
            assert_eq!(board.drafts.len(), 1);
        });
    }

    #[test]
    fn board_requires_the_signed_in_workspace_and_a_trusted_transport() {
        assert!(workspace_matches("http://127.0.0.1:8080/w/test", "test"));
        assert!(workspace_matches("https://board.example/w/acme/", "acme"));
        assert!(!workspace_matches("https://board.example/w/", ""));
        for org in ["a/b", "..", "a%2Fb", "a?token", "a#part", "a b"] {
            assert!(!workspace_matches(&format!("https://board.example/w/{org}"), org));
        }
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

    #[test]
    fn discovers_only_the_active_board_and_respects_explicit_configuration() {
        let board = "https://board.example/w/team";
        let local = "http://localhost:4000/w/team";
        assert_eq!(resolve_board(None, Some(board), "team").as_deref(), Some(board));
        assert_eq!(
            resolve_board(Some(local.into()), Some(board), "team").as_deref(),
            Some(local)
        );
        assert_eq!(resolve_board(Some("invalid".into()), Some(board), "team"), None);
        assert_eq!(resolve_board(None, Some(board), "other"), None);
        assert_eq!(resolve_board(None, Some(local), "team"), None);
        assert_eq!(resolve_board(None, None, "team"), None);
    }
}
