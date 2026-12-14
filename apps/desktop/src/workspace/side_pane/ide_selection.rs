//! Add the focused IDE pane's selection to the current conversation draft.
use super::Workspace;
use crate::workspace::Auth;
use gpui_kit::*;

pub(crate) use crate::ui::actions::AddSelectionToChat;

impl Workspace {
    pub(in crate::workspace) fn ide_selection_keystroke(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !key.key.eq_ignore_ascii_case("l") || !self.ide_active() {
            return false;
        }
        let shortcut = Keystroke::parse(crate::shortcut_label::ADD_IDE_SELECTION).expect("IDE selection shortcut");
        key.modifiers == shortcut.modifiers && self.append_focused_ide_selection(window, cx)
    }

    pub(in crate::workspace) fn add_ide_selection(
        &mut self,
        _: &AddSelectionToChat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.append_focused_ide_selection(window, cx) {
            self.show_notice(
                "Select text to add to Chat.",
                None,
                nexus_desktop_core::notice::NOTICE,
                cx,
            );
        }
    }

    fn append_focused_ide_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.ide_active() || !matches!(self.auth, Auth::SignedIn | Auth::Local) {
            return false;
        }
        let snippet = self
            .side
            .files
            .as_ref()
            .and_then(|files| files.read(cx).selected_code(window, cx))
            .map(|code| {
                let path = code.path.replace(['\r', '\n'], " ");
                let label = if code.first_line == code.last_line {
                    format!("{path}:{}", code.first_line)
                } else {
                    format!("{path}:{}-{}", code.first_line, code.last_line)
                };
                excerpt(&label, code.language, &code.text)
            })
            .or_else(|| {
                let (terminal, text) = self
                    .bottom_terminal()
                    .or(self.ide_terminal())?
                    .read(cx)
                    .selected_output(window, cx)?;
                if text.trim().is_empty() {
                    return None;
                }
                let label = format!("Terminal output · {}", terminal.replace(['\r', '\n'], " "));
                Some(excerpt(&label, "text", &text))
            });
        let Some(snippet) = snippet else { return false };
        self.append_ide_excerpt(snippet, window, cx);
        true
    }

    fn append_ide_excerpt(&mut self, excerpt: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.agent_view_open() {
            self.close_agent_view(cx);
        }
        self.chat_column.ide_chat_open = true;
        self.composer.text.update(cx, |state, cx| {
            let draft = state.value();
            let end = draft.len();
            let separator = if draft.is_empty() || draft.ends_with("\n\n") {
                ""
            } else if draft.ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            state.set_selected_range(end..end, cx);
            state.replace(format!("{separator}{excerpt}"), window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }
}

/// Keep literal output inside the block when the selection includes Markdown fences of its own.
fn excerpt(label: &str, language: &str, text: &str) -> String {
    let longest = text
        .lines()
        .map(|line| line.trim_start().bytes().take_while(|byte| *byte == b'`').count())
        .max()
        .unwrap_or(0);
    let fence = "`".repeat((longest + 1).max(3));
    let newline = if text.ends_with('\n') { "" } else { "\n" };
    format!("{label}\n{fence}{language}\n{text}{newline}{fence}\n\n")
}

#[cfg(test)]
mod tests {
    use super::excerpt;

    #[test]
    fn a_markdown_fence_inside_the_selection_is_preserved() {
        let text = "   ```rust\n  code\n```\n";
        assert_eq!(
            excerpt("notes.md:2-4", "markdown", text),
            format!("notes.md:2-4\n````markdown\n{text}````\n\n"),
        );
    }
}
