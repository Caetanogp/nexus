//! The window's side of retention: it keeps its side chats across a window's closure and adopts them back.
use super::*;

pub(in crate::workspace) struct RetainedSides {
    pub(in crate::workspace) chats: HashMap<String, RetainedChat>,
    pub(in crate::workspace) selected: HashMap<String, String>,
    pub(in crate::workspace) visible: bool,
    pub(in crate::workspace) creation: super::Creation,
}

impl Workspace {
    pub(in crate::workspace) fn retain_side_chats(&mut self, cx: &mut Context<Self>) -> RetainedSides {
        self.side.side_chat_retired = true;
        self.side.side_chat_creation_watch = None;
        self.side.side_chat_creation.detach();
        let mut chats = std::mem::take(&mut self.side.side_chat_waiting);
        for (id, (chat, subscription)) in std::mem::take(&mut self.side.side_chats) {
            drop(subscription);
            chats.insert(id, chat.update(cx, |chat, cx| chat.retain(cx)));
        }
        RetainedSides {
            chats,
            selected: std::mem::take(&mut self.side.side_chat_for),
            visible: self.side.side_chat_visible,
            creation: std::mem::take(&mut self.side.side_chat_creation),
        }
    }
    pub(in crate::workspace) fn restore_side_chats(
        &mut self,
        saved: RetainedSides,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.side.side_chat_retired = false;
        self.side.side_chat_waiting = saved.chats;
        self.side.side_chat_for = saved.selected;
        self.side.side_chat_visible = saved.visible;
        self.side.side_chat_creation = saved.creation;
        self.watch_side_chat_creation(window, cx);
        self.adopt_side_chats(window, cx);
    }
    pub(super) fn adopt_side_chats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side.side_chat_retired {
            return;
        }
        let mut waiting = std::mem::take(&mut self.side.side_chat_waiting);
        for (id, saved) in waiting.drain() {
            if !saved.valid() {
                self.side.side_chat_for.retain(|_, side| side != &id);
                continue;
            }
            let Some(parent) = saved.parent().map(str::to_string) else {
                continue;
            };
            let runs = self
                .side_chat_runs(&parent)
                .filter(|runs| runs.source().eq(saved.source()));
            let Some(runs) = runs else {
                self.side.side_chat_error =
                    Some("Reconnect to the side chat's original machine or take over its store to resume.".into());
                self.side.side_chat_waiting.insert(id, saved);
                continue;
            };
            let chat = cx.new(|cx| SideChat::restore(saved, runs, window, cx));
            self.bind_side_chat(parent, id, chat.clone(), window, cx);
            chat.update(cx, |chat, cx| chat.apply_commands(window, cx));
        }
    }
}
