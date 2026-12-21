//! The Instructions tab: what every agent session in the project reads first. A new session finds them in
//! `CLAUDE.md` and `AGENTS.md` in the folder that holds the project's repositories, so Claude Code and Codex both
//! read them. A project admin edits them in place; a member reads them.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::view::{actions, body, empty_box, failure, info_line, note, primary_small, small_button};
use super::{ProjectPage, Target};
use crate::palette::Palette;

const ABOUT: &str = "Every new cloud agent session in this project reads these first, in CLAUDE.md and AGENTS.md beside \
     its repositories, so Claude Code and Codex both follow them.";

impl ProjectPage {
    pub fn edit_instructions(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let editor = cx.new(|cx| TextareaState::new(window, cx).auto_grow(8, 28).submit_on_enter(false));
        editor.update(cx, |state, cx| {
            state.set_value(text, window, cx);
            state.focus(window, cx);
        });
        self.instructions_editor = Some(editor);
        cx.notify();
    }

    pub fn save_instructions(&mut self, text: String, cx: &mut Context<Self>) {
        let Some(id) = self.gateway_id().map(str::to_string) else {
            return;
        };
        self.instructions_editor = None;
        let project = self.name(cx);
        self.mode
            .update(cx, |mode, cx| mode.save_instructions(&id, &project, text, cx));
        cx.notify();
    }

    pub(super) fn render_instructions(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let _ = window;
        if let Target::Local { line, .. } = &self.target {
            return empty_box(
                "project-instructions-unavailable",
                line.clone(),
                "Project instructions come with Nexus projects. Your repositories' own CLAUDE.md and AGENTS.md work as before.",
                None,
                palette,
            )
            .into_any_element();
        }
        let mode = self.mode.read(cx);
        let Some(page) = self.gateway_id().and_then(|id| mode.page(id)) else {
            return loading(palette);
        };
        let Some(saved) = page.instructions.value.clone() else {
            if let Some(error) = page.instructions.error.clone() {
                return failure(
                    "project-instructions-error",
                    "Instructions didn't load.",
                    error,
                    Some(actions(vec![
                        small_button(
                            "project-instructions-retry",
                            Some(Lucide::RefreshCw),
                            "Retry",
                            false,
                            true,
                            palette,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.retry(cx)))
                        .into_any_element(),
                    ])),
                    palette,
                )
                .into_any_element();
            }
            return loading(palette);
        };
        let Some(saved) = saved else {
            return empty_box(
                "project-instructions-off",
                "Not on for this organization",
                "Nexus does not keep project instructions here yet. Your repositories' own CLAUDE.md and AGENTS.md \
                 work as before.",
                None,
                palette,
            )
            .into_any_element();
        };
        let admin = self.admin(cx);
        let busy = page.writes.instructions_busy();
        let can_write = admin && mode.writes_on() && !busy;
        let mut column = v_flex().gap(px(12.)).child(note(Lucide::Info, ABOUT, palette));
        if let Some(line) = page.writes.instructions_line.clone() {
            column = column.child(failure("project-instructions-refused", line, "", None, palette));
        }
        if !admin {
            column = column.child(info_line(
                "project-instructions-ask",
                Lucide::Lock,
                "Only project admins change the instructions.",
                None,
                None,
                palette,
            ));
        }
        if let Some(editor) = self.instructions_editor.as_ref().filter(|_| admin) {
            let state = editor.clone();
            return body(
                column
                    .child(
                        div()
                            .id("project-instructions-editor")
                            .debug_selector(|| "project-instructions-editor".into())
                            .px(px(14.))
                            .py(px(12.))
                            .rounded(px(crate::tokens::radius::CONTROL))
                            .border_1()
                            .border_color(palette.muted)
                            .bg(palette.raised)
                            .font_family(crate::pages::ui::MONO)
                            .text_size(px(12.5))
                            .child(Textarea::new(editor).appearance(false)),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .child(
                                primary_small("project-instructions-save", None, "Save", can_write, palette).when(
                                    can_write,
                                    |save| {
                                        save.on_click(cx.listener(move |this, _, _, cx| {
                                            let text = state.read(cx).value().to_string();
                                            this.save_instructions(text, cx)
                                        }))
                                    },
                                ),
                            )
                            .child(
                                small_button("project-instructions-cancel", None, "Cancel", true, true, palette)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.instructions_editor = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
                None,
            )
            .into_any_element();
        }
        if saved.trim().is_empty() {
            let buttons = admin.then(|| {
                actions(vec![
                    primary_small(
                        "project-instructions-write",
                        Some(Lucide::Pencil),
                        "Write instructions",
                        can_write,
                        palette,
                    )
                    .when(can_write, |write| {
                        write.on_click(
                            cx.listener(|this, _, window, cx| this.edit_instructions(String::new(), window, cx)),
                        )
                    })
                    .into_any_element(),
                ])
            });
            return body(
                column.child(empty_box(
                    "project-instructions-none",
                    if busy { "Saving…" } else { "No instructions yet" },
                    "Say how work goes here: the commands to run, the conventions to keep, who to ask.",
                    buttons,
                    palette,
                )),
                None,
            )
            .into_any_element();
        }
        if admin {
            let text = saved.clone();
            column = column.child(
                h_flex().child(
                    small_button(
                        "project-instructions-edit",
                        Some(Lucide::Pencil),
                        if busy { "Saving…" } else { "Edit" },
                        false,
                        can_write,
                        palette,
                    )
                    .when(can_write, |edit| {
                        edit.on_click(
                            cx.listener(move |this, _, window, cx| this.edit_instructions(text.clone(), window, cx)),
                        )
                    }),
                ),
            );
        }
        let lines = saved.lines().map(|line| {
            div()
                .px(px(14.))
                .min_h(px(21.))
                .text_color(palette.foreground)
                .child(line.to_string())
        });
        body(
            column.child(
                v_flex()
                    .debug_selector(|| "project-instructions-text".into())
                    .py(px(12.))
                    .rounded(px(crate::tokens::radius::CONTROL))
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.raised)
                    .font_family(crate::pages::ui::MONO)
                    .text_size(px(12.5))
                    .line_height(px(21.))
                    .overflow_hidden()
                    .children(lines),
            ),
            None,
        )
        .into_any_element()
    }
}

fn loading(palette: Palette) -> AnyElement {
    let bar = |width: f32| div().h(px(10.)).w(px(width)).rounded(px(5.)).bg(palette.hover);
    super::view::column()
        .debug_selector(|| "project-page-loading".into())
        .gap(px(12.))
        .child(bar(360.))
        .child(bar(280.))
        .into_any_element()
}
