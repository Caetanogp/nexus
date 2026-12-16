//! The window's side of a side chat's budget (`nexus_desktop_side_chat::budget`): it reads the budget and hands
//! each side chat the line for its own payer.
use super::*;
use nexus_workbench::event::Via;

impl Workspace {
    /// Hand each side chat the budget's line for its payer. Deferred, because a lifted budget sends a held message.
    pub(in crate::workspace) fn push_side_budget(&mut self, cx: &mut Context<Self>) {
        let lines: Vec<_> = self
            .side
            .side_chats
            .values()
            .map(|(chat, _)| {
                let gateway = chat.read(cx).summary().via == Via::Nexus;
                (chat.clone(), self.budget_line_for(gateway, cx))
            })
            .collect();
        if lines.is_empty() {
            return;
        }
        let window = self.window_handle;
        cx.defer(move |cx| {
            let pushed = window.update(cx, |_, window, cx| {
                for (chat, line) in lines {
                    chat.update(cx, |chat, cx| chat.set_budget(line, window, cx));
                }
            });
            if let Err(error) = pushed {
                eprintln!("nexus-desktop-gpui: side chat: budget: {error}");
            }
        });
    }
}
