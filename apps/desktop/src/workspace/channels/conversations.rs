//! Search, profiles, and new conversations belong to the open Board.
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
    Channel,
    Profile,
}

#[derive(Clone)]
pub(super) struct Profile {
    pub actor: String,
    pub name: String,
    pub handle: Option<String>,
    pub avatar: Option<String>,
}

pub(super) struct Panel {
    pub mode: Option<Mode>,
    pub input: Entity<InputState>,
    _typing: Subscription,
    pub profile: Option<Profile>,
    selected: Vec<String>,
    pub results: Option<SearchResults>,
    submitted: Option<String>,
    pub running: Option<Task<()>>,
    pub error: Option<String>,
}

fn channel_name(input: &str) -> Option<String> {
    let name = input.trim();
    let name = name.strip_prefix('#').unwrap_or(name).to_ascii_lowercase();
    (name.len() <= 2048
        && name.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')))
    .then_some(name)
}

enum Answer {
    Channel(nexus_board_client::Channel),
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
                // GPUI can deliver Change after PressEnter even though a single-line
                // field discarded the newline. Only a changed query cancels the task.
                if panel.mode == Some(Mode::Search)
                    && panel.submitted.as_deref() != Some(panel.input.read(cx).value().trim())
                {
                    panel.running = None;
                    panel.results = None;
                    panel.submitted = None;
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
            profile: None,
            selected: vec![],
            results: None,
            submitted: None,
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
        if open.session.is_none() {
            return false;
        }
        if key.key == "escape" {
            self.entity.update(cx, |view, cx| view.escape(window, cx));
            return true;
        }
        if find
            && !key.modifiers.alt
            && !key.modifiers.shift
            && (key.key == "f" || (key.key == "j" && self.has_private_pane(cx)))
            && !open.link.expanded
        {
            self.entity.update(cx, |view, cx| {
                if key.key == "j" {
                    view.toggle_nexus(window, cx);
                } else {
                    view.change_panel(Some(Mode::Search), window, cx);
                }
            });
            return true;
        }
        false
    }
}

impl Channels {
    pub(super) fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.groups.editor.is_some() {
            self.close_group_editor(window, cx);
            return;
        }
        if self.reacting.take().is_some()
            || self.channel_box.editor.picker.take().is_some()
            || self.reply_box.editor.picker.take().is_some()
            || self.deleting.take().is_some()
        {
            self.focus_current(window, cx);
        } else if self.nexus.open {
            self.toggle_nexus(window, cx);
        } else if self.link.expanded {
            self.link.expanded = false;
        } else if self.conversations.mode.is_some() {
            self.change_panel(None, window, cx);
        } else if self.writing.is_some() {
            return;
        } else if self.reply_box.editor.edit.is_some() || self.channel_box.editor.edit.is_some() {
            let pane = if self.reply_box.editor.edit.is_some() {
                super::Pane::Thread
            } else {
                super::Pane::Channel
            };
            self.restore_draft(pane, window, cx);
        } else if self.destination.root.is_some() {
            self.close_thread(window, cx);
        } else {
            self.leave(super::Leave::Home, cx);
        }
        cx.notify();
    }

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
            .map(|id| session.people.get(id).map(String::as_str).unwrap_or("Workspace member"))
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
        panel.profile = None;
        if mode.is_some() {
            self.link.expanded = false;
            self.nexus.open = false;
        }
        self.channel_box.editor.picker = None;
        self.reply_box.editor.picker = None;
        self.reacting = None;
        panel.submitted = None;
        panel.running = None;
        panel.results = None;
        panel.selected.clear();
        panel.error = None;
        panel.input.update(cx, |input, cx| {
            input.set_placeholder(
                if mode == Some(Mode::Channel) {
                    "Channel name"
                } else {
                    "Search"
                },
                window,
                cx,
            );
            input.set_value("", window, cx);
            if matches!(mode, Some(Mode::Search | Mode::People | Mode::Channel)) {
                input.focus(window, cx);
            }
        });
        if mode.is_none() && self.destination.path.is_some() {
            self.focus_current(window, cx);
        }
        cx.notify();
    }

    pub(super) fn message_member(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.conversations.selected = vec![id];
        self.submit_panel(window, cx);
    }

    pub(super) fn start_general(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.change_panel(Some(Mode::Channel), window, cx);
        if self.conversations.mode == Some(Mode::Channel) {
            self.conversations
                .input
                .update(cx, |input, cx| input.set_value("general", window, cx));
            self.submit_panel(window, cx);
        }
    }

    fn submit_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(board) = self.board() else { return };
        let panel = &mut self.conversations;
        let Some(mode) = panel.mode else { return };
        if panel.running.is_some() || self.writing.is_some() {
            return;
        }
        let mut query = panel.input.read(cx).value().trim().to_owned();
        if mode == Mode::Channel {
            let Some(name) = channel_name(&query) else {
                panel.error =
                    Some("Start with a letter or number. Use letters A–Z, numbers, hyphens or underscores.".into());
                cx.notify();
                return;
            };
            if self.directory.channels.iter().any(|channel| channel.path == name) {
                panel.error = Some(format!("#{name} already exists. Choose another name."));
                cx.notify();
                return;
            }
            query = name;
        }
        let selected = panel.selected.clone();
        if mode == Mode::Search && (query.is_empty() || query.encode_utf16().count() > 256) {
            panel.error = Some("Use 1 to 256 characters.".into());
            cx.notify();
            return;
        }
        if matches!(mode, Mode::People | Mode::Profile) && !(1..=2).contains(&selected.len()) {
            panel.error = Some("Choose one or two teammates.".into());
            cx.notify();
            return;
        }
        panel.error = None;
        panel.results = None;
        panel.submitted = (mode == Mode::Search).then(|| query.clone());
        let job = runtime().spawn(async move {
            match mode {
                Mode::Channel => board
                    .create_channel(&query)
                    .await
                    .map(|(channel, _)| Answer::Channel(channel)),
                Mode::Search => board.search(&query).await.map(Answer::Hits),
                Mode::People | Mode::Profile => board.open_direct_message(&selected).await.map(Answer::Room),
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
                        Ok(Ok(Answer::Channel(channel))) => {
                            let path = channel.path.clone();
                            if !this.directory.channels.iter().any(|item| item.path == path) {
                                this.directory.channels.push(channel);
                                this.directory.channels.sort_by(|a, b| a.path.cmp(&b.path));
                            }
                            this.folded.remove("Channels");
                            this.navigate(
                                Destination {
                                    path: Some(path),
                                    root: None,
                                },
                                window,
                                cx,
                            );
                        }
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
                                    Mode::People | Mode::Profile => {
                                        "Could not open this conversation. Check your access and try again."
                                    }
                                    Mode::Channel => "Could not create this channel. Check your access and try again.",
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

#[cfg(test)]
mod tests {
    use super::channel_name;

    #[test]
    fn creates_only_top_level_channel_names() {
        assert_eq!(channel_name(" #Design-2_a ").as_deref(), Some("design-2_a"));
        for invalid in [
            "",
            "#",
            "##name",
            "dm/private",
            "two words",
            "-name",
            "_name",
            &"a".repeat(2049),
        ] {
            assert!(channel_name(invalid).is_none());
        }
    }
}
