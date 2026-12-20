//! The General tab's Project memory section, behind `NEXUS_UI_PROJECT_MEMORY`: whether the project keeps shared
//! notes, whether members write them, and Delete all notes behind a confirmation. A project admin changes them; others
//! read the state. For a project admin, the bots with access to the notes are listed under the switches
//! (`memory_grants.rs`).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::project_memory::MemoryState;

use super::ProjectPage;
use super::general::{card_row, section, section_head};
use super::view::{failure, list, small_button};
use crate::palette::Palette;

/// What the section says of `state`: the switch row's name and its quiet line.
pub(super) fn memory_line(state: &MemoryState) -> (&'static str, &'static str) {
    match (state.enabled, state.member_write) {
        (false, _) => ("Off", "Agents keep notes on each computer only."),
        (true, true) => ("On", "Members and their agents read and write the project's notes."),
        (true, false) => ("On", "Members read the project's notes. Only admins write them."),
    }
}

impl ProjectPage {
    fn set_memory(&mut self, enabled: bool, member_write: Option<bool>, cx: &mut Context<Self>) {
        let Some(id) = self.gateway_id().map(str::to_string) else {
            return;
        };
        self.mode
            .update(cx, |mode, cx| mode.set_memory(&id, enabled, member_write, cx));
    }

    /// Delete the notes as of `version`, the memory version the confirmation opened on.
    fn purge_memory(&mut self, version: i64, cx: &mut Context<Self>) {
        let Some(id) = self.gateway_id().map(str::to_string) else {
            return;
        };
        self.memory_purge_confirm = None;
        self.mode.update(cx, |mode, cx| mode.purge_memory(&id, version, cx));
        cx.notify();
    }

    /// The section, or nothing when the flag is off or this Gateway keeps no project memory.
    pub(super) fn render_memory(&self, palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        if !self.memory_on {
            return None;
        }
        let mode = self.mode.read(cx);
        let page = self.gateway_id().and_then(|id| mode.page(id))?;
        let head = section_head("Project memory", None, None, palette);
        let Some(state) = page.memory.value.clone() else {
            let error = page.memory.error.clone()?;
            let retry = small_button(
                "project-memory-retry",
                Some(Lucide::RefreshCw),
                "Retry",
                false,
                true,
                palette,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(id) = this.gateway_id().map(str::to_string) {
                    this.mode.update(cx, |mode, cx| {
                        mode.load_part(&id, crate::models::project_parts::Which::Memory, cx)
                    });
                }
            }))
            .into_any_element();
            return Some(section(
                head,
                None,
                failure(
                    "project-memory-error",
                    "Project memory didn't load.",
                    error,
                    Some(retry),
                    palette,
                ),
                palette,
            ));
        };
        // None: this Gateway keeps no project memory, so the section stays away.
        let state = state?;
        let busy = page.memory_writes.busy();
        let can = state.access.admin && mode.writes_on() && !busy;
        let (name, detail) = memory_line(&state);
        let mut row = card_row(
            "project-memory-state",
            Lucide::Brain,
            name,
            Some(detail.into()),
            palette,
        );
        if state.access.admin {
            let enabled = state.enabled;
            if enabled {
                let member_write = state.member_write;
                row = row.child(
                    small_button(
                        "project-memory-members",
                        None,
                        if member_write {
                            "Admins only write"
                        } else {
                            "Members write"
                        },
                        true,
                        can,
                        palette,
                    )
                    .when(can, |button| {
                        button
                            .on_click(cx.listener(move |this, _, _, cx| this.set_memory(true, Some(!member_write), cx)))
                    }),
                );
            }
            row = row.child(
                small_button(
                    "project-memory-switch",
                    None,
                    if busy {
                        "Saving…"
                    } else if enabled {
                        "Turn off"
                    } else {
                        "Turn on"
                    },
                    false,
                    can,
                    palette,
                )
                .when(can, |button| {
                    button.on_click(cx.listener(move |this, _, _, cx| this.set_memory(!enabled, None, cx)))
                }),
            );
        }
        let mut body = v_flex().gap(px(8.));
        if let Some(line) = page.memory_writes.line.clone() {
            body = body.child(failure("project-memory-refused", line, "", None, palette));
        }
        body = body.child(list(vec![row.into_any_element()], palette));
        // Gateway deletes the notes only while memory is off.
        if state.access.admin && !state.enabled {
            body = body.child(self.render_purge(state.version, can, palette, cx));
        } else if state.access.admin {
            body = body.child(
                div()
                    .debug_selector(|| "project-memory-purge-off-first".into())
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .child("To delete all notes, turn project memory off first."),
            );
        }
        if let Some(grants) = self.render_grants(&state, palette, cx) {
            body = body.child(grants);
        }
        Some(section(
            head,
            Some("Agents in this project share these notes. Notes stay on Nexus Gateway, readable by its admins."),
            body,
            palette,
        ))
    }

    fn render_purge(&self, version: i64, can: bool, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        if let Some(shown) = self.memory_purge_confirm {
            return h_flex()
                .debug_selector(|| "project-memory-purge-confirm".into())
                .gap(px(8.))
                .text_size(px(12.5))
                .text_color(palette.muted)
                .child(
                    div()
                        .flex_1()
                        .child("Delete every note for everyone? This can't be undone."),
                )
                .child(
                    small_button("project-memory-purge-yes", None, "Delete notes", false, can, palette)
                        .text_color(palette.destructive)
                        .when(can, |button| {
                            button.on_click(cx.listener(move |this, _, _, cx| this.purge_memory(shown, cx)))
                        }),
                )
                .child(
                    small_button("project-memory-purge-no", None, "Cancel", true, true, palette).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.memory_purge_confirm = None;
                            cx.notify();
                        },
                    )),
                )
                .into_any_element();
        }
        h_flex()
            .child(
                small_button("project-memory-purge", None, "Delete all notes…", true, can, palette).when(
                    can,
                    |button| {
                        button.on_click(cx.listener(move |this, _, _, cx| {
                            this.memory_purge_confirm = Some(version);
                            cx.notify();
                        }))
                    },
                ),
            )
            .into_any_element()
    }
}
