//! A search or a new private conversation belongs to the open Board, never the whole application.
mod view;

use super::{
    Channels, ChannelsOpen, Context, Destination, Entity, InputEvent, Keystroke, Subscription, Task, Window, Workspace,
    runtime,
};
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use nexus_board_client::{DirectMessage, SearchResults};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mode {
    Search,
    People,
}

pub(super) struct Panel {
    pub mode: Option<Mode>,
    pub input: Entity<InputState>,
    _typing: Subscription,
    selected: Vec<String>,
    pub results: Option<SearchResults>,
    running: Option<Task<()>>,
    error: Option<String>,
}

enum Answer {
    Hits(SearchResults),
    Room(DirectMessage),
}

impl Panel {
    pub fn new(window: &mut Window, cx: &mut Context<Channels>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let typing = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { shift: false, .. } => this.submit_panel(window, cx),
            InputEvent::Change => {
                let panel = &mut this.conversations;
                if panel.mode == Some(Mode::Search) {
                    panel.running = None;
                    panel.results = None;
                    panel.error = None;
                }
                cx.notify();
            }
            _ => {}
        });
        Self {
            mode: None,
            input,
            _typing: typing,
            selected: vec![],
            results: None,
            running: None,
            error: None,
        }
    }
}

impl ChannelsOpen {
    pub(in crate::workspace) fn key(&self, key: &Keystroke, window: &mut Window, cx: &mut Context<Workspace>) -> bool {
        let find = if cfg!(target_os = "macos") {
            key.modifiers.platform
        } else {
            key.modifiers.control
        };
        let open = self.entity.read(cx);
        if open.link.expanded || open.session.is_none() {
            return false;
        }
        let mode = if find && !key.modifiers.alt && !key.modifiers.shift && key.key == "f" {
            Some(Mode::Search)
        } else if key.key == "escape" && open.conversations.mode.is_some() {
            None
        } else {
            return false;
        };
        self.entity.update(cx, |view, cx| view.change_panel(mode, window, cx));
        true
    }
}

impl Channels {
    pub(super) fn path_label(&self, path: &str) -> String {
        let Some(room) = self.directory.room(path) else {
            return format!("# {}", self.directory.name(path));
        };
        let Some(session) = &self.session else {
            return "Direct message".into();
        };
        let current = session.actor.strip_prefix("nexus:user:");
        let names = room
            .members
            .iter()
            .filter(|id| Some(id.as_str()) != current)
            .map(|id| session.people.get(id).unwrap_or(id).as_str())
            .collect::<Vec<_>>();
        format!("@ {}", names.join(", "))
    }

    pub(super) fn change_panel(&mut self, mode: Option<Mode>, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing.is_some() {
            return;
        }
        let panel = &mut self.conversations;
        if panel.mode == mode && mode.is_none() {
            return;
        }
        panel.mode = mode;
        panel.running = None;
        panel.results = None;
        panel.selected.clear();
        panel.error = None;
        panel.input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            if mode.is_some() {
                input.focus(window, cx);
            }
        });
        if mode.is_none() && self.destination.path.is_some() {
            self.input.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    fn submit_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(board) = self.board() else { return };
        let panel = &mut self.conversations;
        let Some(mode) = panel.mode else { return };
        if panel.running.is_some() || self.writing.is_some() {
            return;
        }
        let query = panel.input.read(cx).value().trim().to_owned();
        let selected = panel.selected.clone();
        if mode == Mode::Search && (query.is_empty() || query.encode_utf16().count() > 256) {
            panel.error = Some("Use 1 to 256 characters.".into());
            cx.notify();
            return;
        }
        if mode == Mode::People && !(1..=2).contains(&selected.len()) {
            panel.error = Some("Choose one or two teammates.".into());
            cx.notify();
            return;
        }
        panel.error = None;
        panel.results = None;
        let job = runtime().spawn(async move {
            match mode {
                Mode::Search => board.search(&query).await.map(Answer::Hits),
                Mode::People => board.open_direct_message(&selected).await.map(Answer::Room),
            }
        });
        panel.running = Some(cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            if this
                .update_in(cx, |this, window, cx| {
                    this.conversations.running = None;
                    if this.board().is_none() {
                        return;
                    }
                    match result {
                        Ok(Ok(Answer::Room(room))) if room.path.starts_with("dm/") => {
                            let to = Destination {
                                path: Some(room.path.clone()),
                                root: None,
                            };
                            this.directory.include(room);
                            this.navigate(to, window, cx);
                        }
                        Ok(Ok(Answer::Hits(hits))) => this.conversations.results = Some(hits),
                        Ok(Err(nexus_board_client::Error::NotFound(_))) => {
                            this.conversations.error = Some("This Board does not support this feature yet.".into());
                        }
                        _ => {
                            this.conversations.error = Some(
                                match mode {
                                    Mode::People => {
                                        "Could not open this conversation. Check your access and try again."
                                    }
                                    Mode::Search => "Could not search this workspace. Try again.",
                                }
                                .into(),
                            )
                        }
                    }
                    cx.notify();
                })
                .is_err()
            {
                log::debug!("Board closed during search or conversation setup");
            }
        }));
        cx.notify();
    }
}
