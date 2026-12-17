//! The bottom panel: the folder's own terminals (tabs and splits, `side/terminals.rs`) under the session and the
//! Workbench, or under the IDE's files. ⌃` shows or hides it, ⇧⌃` maximizes it, and its top edge resizes it. Its layout
//! is kept per project on this device (`bottom_layout.rs`); View › Reset Layout puts the project's back. A session's
//! Commands stay the Workbench's Terminal tab.
use std::path::Path;
use std::time::Duration;

use gpui_kit::component::resizable::{HandleEdge, resize_handle};

use super::bottom_layout::{self, Layout, Layouts, Show};
use super::*;

/// How long a layout change settles before it is written: a drag of the top edge writes once.
const SAVE_SETTLE: Duration = Duration::from_millis(400);

pub(super) struct Panel {
    /// The shell set this scope is presenting. The Workbench owns its lifetime.
    shown: Option<(Scope, PathBuf)>,
    pub(super) layouts: Layouts,
    /// The scope whose saved layout was last brought back, so a failed restore is not tried on every frame.
    restored: Option<Scope>,
    save: Option<Task<()>>,
}

impl Panel {
    pub(super) fn load() -> Panel {
        Panel {
            shown: None,
            layouts: Layouts::load(),
            restored: None,
            save: None,
        }
    }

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

    /// The window's private shells went: nothing is presented, and the saved layouts stay.
    pub(super) fn close_all(&mut self) {
        self.shown = None;
        self.restored = None;
    }
}

#[derive(Clone)]
struct ResizeTerminal;

impl Render for ResizeTerminal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// The room under the head, which the panel shares with the session.
fn room(window: &Window) -> f32 {
    let chrome = crate::tokens::HEAD + crate::frost::INSET;
    (f32::from(window.viewport_size().height) - chrome).max(0.)
}

impl Workspace {
    pub(in crate::workspace) fn bottom_terminal(&self) -> Option<&Entity<TerminalSet>> {
        let (scope, key) = self.side.bottom.shown.as_ref()?;
        if !self.side.bottom_beta || self.workbench_hidden() || self.side.scope.as_ref() != Some(scope) {
            return None;
        }
        self.side.terminals.get(key).map(|(set, _)| set)
    }

    /// The project the layout is kept under: a session's project, or "" where there is none.
    pub(super) fn layout_key(&self) -> String {
        match &self.side.scope {
            Some(Scope::Project(id)) => id.clone(),
            Some(Scope::Session(id)) => self
                .session_by_id(id)
                .map(|session| session.project_id.clone())
                .unwrap_or_default(),
            Some(Scope::Home | Scope::Chat(_)) | None => String::new(),
        }
    }

    pub(in crate::workspace) fn bottom_layout(&self) -> Layout {
        self.side.bottom.layouts.get(&self.layout_key())
    }

    /// Whether the panel takes the whole workspace under the head.
    pub(in crate::workspace) fn bottom_maximized(&self) -> bool {
        self.bottom_terminal().is_some() && self.bottom_layout().maximized()
    }

    fn set_bottom_layout(&mut self, layout: Layout, cx: &mut Context<Self>) {
        let key = self.layout_key();
        if self.side.bottom.layouts.set(&key, layout) {
            self.save_bottom_layouts(cx);
        }
    }

    /// Write the layouts once they settle. A newer change replaces the waiting write.
    fn save_bottom_layouts(&mut self, cx: &mut Context<Self>) {
        let Some((file, saved)) = self.side.bottom.layouts.snapshot() else {
            return;
        };
        self.side.bottom.save = Some(cx.spawn(async move |_, cx| {
            cx.background_executor().timer(SAVE_SETTLE).await;
            let written = cx
                .background_executor()
                .spawn(async move { bottom_layout::save_at(&file, &saved) })
                .await;
            if let Err(error) = written {
                log::warn!("bottom panel layout: {error}");
            }
        }));
    }

    pub(super) fn private_terminal_in_workbench(&self) -> bool {
        self.side.tool == Tool::Terminal
            && !self.side.has_commands()
            && !self.side.side_chat_visible
            && self.side.connection.is_none()
    }

    /// ⌃`: show the panel, or hide it.
    pub(super) fn toggle_bottom_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.bottom_terminal().is_some() {
            self.hide_bottom_panel(window, cx);
        } else {
            self.open_bottom_panel(false, window, cx);
        }
    }

    pub(super) fn hide_bottom_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.side.bottom.shown = None;
        let layout = self.bottom_layout();
        self.set_bottom_layout(
            Layout {
                show: Show::Hidden,
                ..layout
            },
            cx,
        );
        self.focus_after_bottom_panel(window, cx);
        cx.notify();
    }

    fn focus_after_bottom_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ide_active() {
            self.focus_ide_editor(window, cx);
        } else {
            self.focus_composer(window, cx);
        }
    }

    /// Show the panel with the scope's shells, a new one when `new`, and give it the keys. None when the scope has no
    /// shells (a notice says why).
    pub(super) fn open_bottom_panel(
        &mut self,
        new: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TerminalSet>> {
        self.sync_side(window, cx);
        let (set, _) = self.place_bottom_panel(new, true, window, cx)?;
        set.update(cx, |set, cx| set.focus(window, cx));
        cx.notify();
        Some(set)
    }

    /// Put the scope's shells in the panel and show it. The set, and whether it was made now. `notice` says why it
    /// can't; a restore stays quiet.
    pub(super) fn place_bottom_panel(
        &mut self,
        new: bool,
        notice: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(Entity<TerminalSet>, bool)> {
        if !self.side.bottom_beta || self.workbench_hidden() {
            return None;
        }
        let scope = self.side_scope(cx);
        let (key, set, fresh) = match self.bottom_shell_set(&scope, new, window, cx) {
            Ok(set) => set,
            Err(error) => {
                if notice {
                    self.show_notice(error, None, nexus_desktop_core::notice::NOTICE, cx);
                }
                return None;
            }
        };
        self.side.bottom.shown = Some((scope, key));
        let layout = self.bottom_layout();
        if !layout.visible() {
            self.set_bottom_layout(layout.toggled(), cx);
        }
        // The panel draws them as terminals, not as a draft's Commands.
        set.update(cx, |set, cx| set.set_commands_look(false, cx));
        // The Workbench gives the room back when it showed these same shells, or the IDE's editor needs it.
        if self.side.tool == Tool::Terminal
            && !self.side.side_chat_visible
            && self.side.connection.is_none()
            && (self.ide_active() || self.side.terminal() == Some(&set))
        {
            self.side.open = false;
            self.side.maximized = false;
            self.side.plus_menu = false;
            self.manual_workbench();
        }
        Some((set, fresh))
    }

    /// On a new screen: the project's saved layout shows the panel again, once per scope.
    pub(super) fn restore_bottom_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let scope = self.side.scope.clone();
        if self.side.bottom.restored == scope {
            return;
        }
        self.side.bottom.restored = scope;
        if self.bottom_terminal().is_none() && self.bottom_layout().visible() {
            self.place_bottom_panel(false, false, window, cx);
        }
    }

    /// ⇧⌃`: maximize the panel, showing it first, or put it back at its height.
    pub(crate) fn on_maximize_terminal(&mut self, _: &MaximizeTerminal, window: &mut Window, cx: &mut Context<Self>) {
        if self.workbench_hidden() {
            return;
        }
        if self.bottom_terminal().is_none() && self.open_bottom_panel(false, window, cx).is_none() {
            return;
        }
        let layout = self.bottom_layout().maximize_toggled();
        self.set_bottom_layout(layout, cx);
        cx.notify();
    }

    /// View › Reset Layout: the project's saved layout goes, and the panel is as it starts: hidden, a third high.
    pub(crate) fn on_reset_layout(&mut self, _: &ResetLayout, window: &mut Window, cx: &mut Context<Self>) {
        if !self.side.bottom_beta {
            return;
        }
        let key = self.layout_key();
        if self.side.bottom.layouts.reset(&key) {
            self.save_bottom_layouts(cx);
        }
        if self.bottom_terminal().is_some() {
            self.side.bottom.shown = None;
            self.focus_after_bottom_panel(window, cx);
        }
        cx.notify();
    }

    fn bottom_shell_set(
        &mut self,
        scope: &Scope,
        new: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(PathBuf, Entity<TerminalSet>, bool), String> {
        if self.side.scope.as_ref() != Some(scope) {
            return Err("The session is still opening. Try the terminal again in a moment.".into());
        }
        let remote = self.side.server.is_some();
        if remote && self.open_session_asleep() {
            return Err(crate::i18n::tr(super::super::cloud_asleep::NO_SHELL).to_string());
        }
        let key = match scope {
            _ if remote => self.side.terminal_key(),
            Scope::Home | Scope::Chat(_) => self.side.terminal_key(),
            Scope::Project(_) => self.scope_folder(scope)?.path,
            // A session whose folder is not known yet keeps the Workbench's folder, as its Terminal did.
            Scope::Session(_) => match self.scope_folder(scope) {
                Ok(folder) => folder.path,
                Err(_) => self.side.terminal_key(),
            },
        };
        if let Some((set, _)) = self.side.terminals.get(&key) {
            let set = set.clone();
            if new {
                set.update(cx, |set, cx| set.add(cx));
            }
            return Ok((key, set, false));
        }
        let set = if remote {
            self.ensure_server_terminal(window, cx)
                .ok_or_else(|| crate::side::server::NO_TERMINAL.to_string())?
        } else {
            self.ensure_local_terminal_at(key.clone(), window, cx)
        };
        Ok((key, set, true))
    }

    pub(in crate::workspace) fn render_bottom_panel_toggle(
        &self,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.side.bottom_beta || self.workbench_hidden() {
            return None;
        }
        let shown = self.bottom_terminal().is_some();
        Some(
            bar_button("toggle-bottom-panel", Lucide::SquareTerminal, palette)
                .debug_selector(|| "toggle-bottom-panel".into())
                .mr(px(4.))
                .when(shown, |button| button.bg(palette.selected))
                .tooltip(move |window, cx| {
                    crate::key_bindings::tooltip(
                        if shown { "Hide terminal" } else { "Show terminal" },
                        "toggle-terminal",
                    )
                    .build(window, cx)
                })
                .on_click(cx.listener(|this, _, window, cx| this.toggle_bottom_panel(window, cx)))
                .into_any_element(),
        )
    }

    pub(in crate::workspace) fn render_bottom_panel(
        &self,
        palette: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let set = self.bottom_terminal()?.clone();
        // Its shells went when the machine slept.
        let asleep = super::super::cloud_asleep::tab(self, Tool::Terminal, palette, cx);
        let set = asleep.unwrap_or_else(|| set.into_any_element());
        let layout = self.bottom_layout();
        let maximized = layout.maximized();
        let grip = resize_handle("bottom-panel-resize", Axis::Vertical)
            .inside(HandleEdge::Leading)
            .debug_selector(|| "bottom-panel-resize".into())
            .on_drag(ResizeTerminal, |_, _, _, cx| cx.new(|_| ResizeTerminal))
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<ResizeTerminal>, window, cx| {
                let requested = f32::from(window.viewport_size().height - event.event.position.y);
                let next = bottom_layout::height(room(window), Some(requested));
                let layout = this.bottom_layout();
                if this.bottom_terminal().is_some() && layout.height != Some(next) {
                    this.set_bottom_layout(layout.resized(next), cx);
                    cx.notify();
                }
            }));
        let (size_icon, size_tip) = if maximized {
            (Lucide::Minimize2, "Restore the terminal")
        } else {
            (Lucide::Maximize2, "Maximize the terminal")
        };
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
                bar_button("new-bottom-terminal", Lucide::Plus, palette)
                    .debug_selector(|| "new-bottom-terminal".into())
                    .tooltip(|window, cx| Tooltip::new("New terminal").build(window, cx))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_bottom_panel(true, window, cx);
                    })),
            )
            .child(
                bar_button("maximize-bottom-panel", size_icon, palette)
                    .debug_selector(|| "maximize-bottom-panel".into())
                    .tooltip(move |window, cx| {
                        crate::shortcut_label::tooltip(size_tip, crate::shortcut_label::MAXIMIZE_TERMINAL)
                            .build(window, cx)
                    })
                    .on_click(
                        cx.listener(|this, _, window, cx| this.on_maximize_terminal(&MaximizeTerminal, window, cx)),
                    ),
            )
            .child(
                bar_button("hide-bottom-panel", Lucide::X, palette)
                    .tooltip(|window, cx| Tooltip::new("Hide terminal").build(window, cx))
                    .on_click(cx.listener(|this, _, window, cx| this.hide_bottom_panel(window, cx))),
            );
        Some(
            v_flex()
                .id("bottom-panel")
                .debug_selector(|| "bottom-panel".into())
                .relative()
                .w_full()
                .overflow_hidden()
                .border_t(px(crate::tokens::HAIRLINE))
                .border_color(palette.border)
                .map(|panel| {
                    if maximized {
                        panel.flex_1().min_h(px(0.))
                    } else {
                        panel
                            .flex_none()
                            .h(px(bottom_layout::height(room(window), layout.height)))
                    }
                })
                .child(header)
                .child(div().flex_1().min_h(px(0.)).child(set))
                .when(!maximized, |panel| panel.child(grip))
                .into_any_element(),
        )
    }
}
