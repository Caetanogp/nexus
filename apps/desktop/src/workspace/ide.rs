//! The editor layout uses the Workbench's Files view beside a project's or session's Chat.
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{View, Workspace};
use crate::palette::Palette;

const CHAT_MIN: f32 = 240.;
const EDITOR_MIN: f32 = 300.;
const EXPLORER_MIN: f32 = 140.;
const GRIP_WIDTH: f32 = 8.;

#[derive(Clone)]
struct ResizeChat;

impl Render for ResizeChat {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl Workspace {
    pub(in crate::workspace) fn local_ide_project(&self) -> Option<&str> {
        let project = match &self.view {
            View::NewCode if !self.cloud_ui.on => self.code_form.project.as_deref(),
            View::Code(view) if view.is_draft() => view
                .pending
                .as_ref()
                .filter(|pending| pending.cloud.is_none())
                .map(|pending| pending.new.project_id.as_str()),
            _ => None,
        }?;
        self.side
            .project_editor
            .matches(project, self.code.as_ref()?)
            .then_some(project)
    }

    pub(super) fn can_show_ide(&self) -> bool {
        self.side.ide_beta
            && (matches!(&self.view, View::Code(view) if !view.is_draft()) || self.local_ide_project().is_some())
    }

    pub(super) fn ide_chat_width(&self, window: &Window, cx: &App) -> f32 {
        if !self.chat_column.ide_chat_open {
            return 0.;
        }
        chat_width(
            f32::from(window.viewport_size().width),
            self.chat_column.ide_width,
            self.ide_explorer_visible(cx),
        )
    }

    pub(super) fn render_ide_chat_toggle(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.ide_active() {
            return None;
        }
        let open = self.chat_column.ide_chat_open;
        Some(
            crate::side::chip("toggle-ide-chat", "Chat", open, palette)
                .flex_none()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .debug_selector(|| "toggle-ide-chat".into())
                .mr(px(4.))
                .tooltip(move |window, cx| Tooltip::new(if open { "Hide Chat" } else { "Show Chat" }).build(window, cx))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.chat_column.ide_chat_open = !this.chat_column.ide_chat_open;
                    if !this.chat_column.ide_chat_open
                        && this.composer.text.focus_handle(cx).contains_focused(window, cx)
                    {
                        this.focus_ide_editor(window, cx);
                    }
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    fn set_ide_chat_width(&mut self, width: Option<f32>, window: &Window, cx: &mut Context<Self>) {
        let room = f32::from(window.viewport_size().width);
        let width = width.map(|width| chat_width(room, Some(width.round()), self.ide_explorer_visible(cx)));
        if self.chat_column.ide_width != width {
            self.chat_column.ide_width = width;
            cx.notify();
        }
    }

    fn render_chat_resize(&self, width: f32, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("ide-chat-resize")
            .debug_selector(|| "ide-chat-resize".into())
            .absolute()
            .right(px(width - GRIP_WIDTH / 2.))
            .top_0()
            .bottom_0()
            .w(px(GRIP_WIDTH))
            .occlude()
            .cursor_col_resize()
            .hover(|style| style.bg(palette.hover))
            .focusable()
            .tab_index(0)
            .focus(|style| style.bg(palette.selected))
            .tooltip(|window, cx| Tooltip::new("Drag to resize chat. Double-click to reset.").build(window, cx))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    if event.click_count == 2 {
                        this.set_ide_chat_width(None, window, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let step = match event.keystroke.key.as_str() {
                    "left" => 16.,
                    "right" => -16.,
                    _ => return,
                };
                this.set_ide_chat_width(Some(this.ide_chat_width(window, cx) + step), window, cx);
                cx.stop_propagation();
            }))
            .on_drag(ResizeChat, |_, _, _, cx| cx.new(|_| ResizeChat))
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<ResizeChat>, window, cx| {
                let width = f32::from(window.viewport_size().width - event.event.position.x);
                this.set_ide_chat_width(Some(width), window, cx);
            }))
    }

    pub(super) fn render_ide_toggle(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.can_show_ide() {
            return None;
        }
        let active = self.ide_active();
        let label = if active { "Leave IDE mode" } else { "Open IDE mode" };
        Some(
            crate::side::chip("toggle-code-ide", "IDE", active, palette)
                .flex_none()
                .debug_selector(|| "toggle-code-ide".into())
                .mr(px(8.))
                .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                // The compact Workbench closes on an outside press and moves the title buttons.
                // Handle the same press, before that layout change can redirect the release.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.toggle_ide(window, cx);
                    }),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_ide(
        &self,
        palette: Palette,
        window: &Window,
        workbench: Option<AnyElement>,
        workbench_maximized: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = self.ide_chat_width(window, cx);
        let chat_title = if self.agent_view_open() { "Agent" } else { "Chat" };
        h_flex()
            .id("code-ide")
            .on_action(cx.listener(Self::add_ide_selection))
            .debug_selector(|| "code-ide".into())
            .relative()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .overflow_hidden()
                    .when(!self.bottom_maximized(), |column| {
                        column.child(
                            h_flex()
                                .relative()
                                .flex_1()
                                .min_h(px(0.))
                                .min_w(px(0.))
                                .w_full()
                                .overflow_hidden()
                                .when(!workbench_maximized, |area| {
                                    area.child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .h_full()
                                            .overflow_hidden()
                                            .capture_any_mouse_down(
                                                cx.listener(|this, _, _, _| this.manual_workbench()),
                                            )
                                            .capture_key_down(cx.listener(|this, _, _, _| this.manual_workbench()))
                                            .child(self.render_files_body(palette, cx)),
                                    )
                                })
                                .children(workbench),
                        )
                    })
                    .children(self.render_bottom_panel(palette, window, cx))
                    .children(self.render_ide_terminal(palette, window, cx)),
            )
            .when(self.chat_column.ide_chat_open, |ide| {
                ide.child(
                    v_flex()
                        .id("ide-chat")
                        .debug_selector(|| "ide-chat".into())
                        .flex_none()
                        .w(px(width))
                        .min_w(px(0.))
                        .h_full()
                        .overflow_hidden()
                        .border_l_1()
                        .border_color(palette.border)
                        .child(
                            h_flex()
                                .flex_none()
                                .h(px(crate::tokens::HEAD))
                                .px(px(crate::side::INSET))
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(palette.foreground)
                                .child(chat_title),
                        )
                        .child(div().flex_1().min_h(px(0.)).min_w(px(0.)).children(self.panes.clone())),
                )
                .child(self.render_chat_resize(width, palette, cx))
            })
            .into_any_element()
    }
}

fn chat_width(room: f32, preferred: Option<f32>, explorer: bool) -> f32 {
    let room = room.max(0.);
    let default = (room * 0.32).clamp(280., 420.).min(room * 0.46);
    let minimum = CHAT_MIN.min(room * 0.34);
    let (files, chat_share) = if explorer {
        (EDITOR_MIN + EXPLORER_MIN, 0.42)
    } else {
        (EDITOR_MIN, 0.58)
    };
    let maximum = (room - files).max(room * chat_share).min(room * 0.72);
    preferred.unwrap_or(default).clamp(minimum, maximum)
}
