//! The IDE's integrated terminal, using the Workbench's existing project and server shell sets. With the bottom panel
//! on (`bottom_panel.rs`), that panel is the IDE's terminal instead.
use std::path::Path;

use gpui_kit::component::resizable::{HandleEdge, resize_handle};

use super::*;

#[derive(Default)]
pub(super) struct Panel {
    /// The shell set this scope is presenting. The Workbench owns its lifetime.
    shown: Option<(Scope, PathBuf)>,
    height: Option<f32>,
}

impl Panel {
    pub(super) fn carry_project(&mut self, project: &str, session: String, folder: &Path) {
        if let Some((scope, key)) = &mut self.shown
            && matches!(scope, Scope::Project(id) if id == project)
            && key.as_path() == folder
        {
            *scope = Scope::Session(session);
        }
    }

    pub(super) fn close(&mut self, path: &Path) {
        if self.shown.as_ref().is_some_and(|(_, key)| key == path) {
            self.shown = None;
        }
    }
}

#[derive(Clone)]
struct ResizeTerminal;

impl Render for ResizeTerminal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

fn height(window: &Window, preferred: Option<f32>) -> f32 {
    let chrome = crate::tokens::HEAD + crate::frost::INSET;
    let room = (f32::from(window.viewport_size().height) - chrome).max(0.);
    preferred.unwrap_or(260.).clamp(144_f32.min(room * 0.3), room * 0.62)
}

impl Workspace {
    pub(in crate::workspace) fn ide_terminal(&self) -> Option<&Entity<TerminalSet>> {
        let (scope, key) = self.side.ide_terminal.shown.as_ref()?;
        if self.side.bottom_beta || !self.ide_active() || self.side.scope.as_ref() != Some(scope) {
            return None;
        }
        self.side.terminals.get(key).map(|(set, _)| set)
    }

    pub(super) fn toggle_ide_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ide_terminal().is_some() {
            self.hide_ide_terminal(window, cx);
        } else {
            self.open_ide_terminal(false, window, cx);
        }
    }

    pub(super) fn hide_ide_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.side.ide_terminal.shown = None;
        self.focus_ide_editor(window, cx);
        cx.notify();
    }

    pub(super) fn open_ide_terminal(&mut self, new: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_side(window, cx);
        if !self.ide_active() {
            return;
        }
        let scope = self.side_scope(cx);
        let (key, set) = match self.ide_shell_set(&scope, new, window, cx) {
            Ok(set) => set,
            Err(error) => {
                self.show_notice(error, None, nexus_desktop_core::notice::NOTICE, cx);
                return;
            }
        };
        self.side.ide_terminal.shown = Some((scope, key));
        // Give the editor back the room when the person comes from the Commands tab.
        if self.side.tool == Tool::Terminal && !self.side.side_chat_visible && self.side.connection.is_none() {
            self.side.open = false;
            self.side.maximized = false;
            self.side.plus_menu = false;
            self.manual_workbench();
        }
        set.update(cx, |set, cx| set.focus(window, cx));
        cx.notify();
    }

    fn ide_shell_set(
        &mut self,
        scope: &Scope,
        new: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(PathBuf, Entity<TerminalSet>), String> {
        if self.side.scope.as_ref() != Some(scope) {
            return Err("The session is still opening. Try the terminal again in a moment.".into());
        }
        let remote = self.side.server.is_some();
        if remote && self.open_session_asleep() {
            return Err(crate::i18n::tr(super::super::cloud_asleep::NO_SHELL).to_string());
        }
        let key = if remote {
            self.side.terminal_key()
        } else {
            self.scope_folder(scope)?.path
        };
        let set = if let Some((set, _)) = self.side.terminals.get(&key) {
            let set = set.clone();
            if new {
                set.update(cx, |set, cx| set.add(cx));
            }
            set
        } else if remote {
            self.ensure_server_terminal(window, cx)
                .ok_or_else(|| crate::side::server::NO_TERMINAL.to_string())?
        } else {
            self.ensure_local_terminal_at(key.clone(), window, cx)
        };
        Ok((key, set))
    }

    pub(in crate::workspace) fn render_ide_terminal_toggle(
        &self,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.side.bottom_beta || !self.ide_active() {
            return None;
        }
        let shown = self.ide_terminal().is_some();
        Some(
            bar_button("toggle-ide-terminal", Lucide::SquareTerminal, palette)
                .debug_selector(|| "toggle-ide-terminal".into())
                .mr(px(4.))
                .when(shown, |button| button.bg(palette.selected))
                .tooltip(move |window, cx| {
                    crate::key_bindings::tooltip(
                        if shown { "Hide terminal" } else { "Show terminal" },
                        "toggle-terminal",
                    )
                    .build(window, cx)
                })
                .on_click(cx.listener(|this, _, window, cx| this.toggle_ide_terminal(window, cx)))
                .into_any_element(),
        )
    }

    pub(in crate::workspace) fn render_ide_terminal(
        &self,
        palette: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let set = self.ide_terminal()?.clone();
        // Its shells went when the machine slept.
        let asleep = super::super::cloud_asleep::tab(self, Tool::Terminal, palette, cx);
        let set = asleep.unwrap_or_else(|| set.into_any_element());
        let preferred = self.side.ide_terminal.height;
        let grip = resize_handle("ide-terminal-resize", Axis::Vertical)
            .inside(HandleEdge::Leading)
            .debug_selector(|| "ide-terminal-resize".into())
            .on_drag(ResizeTerminal, |_, _, _, cx| cx.new(|_| ResizeTerminal))
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<ResizeTerminal>, window, cx| {
                let requested = f32::from(window.viewport_size().height - event.event.position.y);
                let next = Some(height(window, Some(requested.round())));
                if this.ide_active() && this.side.ide_terminal.height != next {
                    this.side.ide_terminal.height = next;
                    cx.notify();
                }
            }));
        let header = h_flex()
            .flex_none()
            .h(px(crate::tokens::HEAD))
            .px(px(crate::side::INSET))
            .gap(px(2.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .child("Terminal"),
            )
            .child(
                bar_button("new-ide-terminal", Lucide::Plus, palette)
                    .debug_selector(|| "new-ide-terminal".into())
                    .tooltip(|window, cx| Tooltip::new("New terminal").build(window, cx))
                    .on_click(cx.listener(|this, _, window, cx| this.open_ide_terminal(true, window, cx))),
            )
            .child(
                bar_button("hide-ide-terminal", Lucide::X, palette)
                    .tooltip(|window, cx| Tooltip::new("Hide terminal").build(window, cx))
                    .on_click(cx.listener(|this, _, window, cx| this.hide_ide_terminal(window, cx))),
            );
        Some(
            v_flex()
                .id("ide-terminal-panel")
                .debug_selector(|| "ide-terminal-panel".into())
                .relative()
                .flex_none()
                .w_full()
                .h(px(height(window, preferred)))
                .overflow_hidden()
                .child(header)
                .child(div().flex_1().min_h(px(0.)).child(set))
                .child(grip)
                .into_any_element(),
        )
    }
}
