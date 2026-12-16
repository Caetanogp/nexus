use futures::future::join_all;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_agent_memory::Sharing;
use serde_json::json;

use super::claude_trust::trust_reply;
use super::overlay::OverlaySlot;
use super::project_memory_menu::{CHOICES, radio, selected, sharing_reply, value_label};
use super::project_trust_row::{TrustRow, trust_row};
use super::sidebar::{hint, menu_row_with_icon_color};
use super::{Workspace, glyph, menu_item_hover};
use crate::i18n::tr;
use crate::palette::Palette;
use gpui_kit::component::{h_flex, v_flex};

struct RowFocus {
    handle: FocusHandle,
    _listeners: [Subscription; 2],
}

impl Workspace {
    pub(super) fn read_project_menu_trust(&mut self, ids: &[String], cx: &mut Context<Self>) {
        self.claude_trust.menu_ids = ids.to_vec();
        self.claude_trust.menu_reading.clear();
        self.claude_trust.menu_answers.clear();
        for id in ids {
            self.read_project_trust(id.clone(), cx);
        }
        cx.notify();
    }

    pub(super) fn read_project_trust(&mut self, id: String, cx: &mut Context<Self>) {
        // The write starts a fresh read when it finishes.
        if self.claude_trust.saving.contains(&id) {
            return;
        }
        // Do not show a cached decision while a fresh read is pending or has failed.
        self.claude_trust.read.remove(&id);
        self.claude_trust.menu_answers.remove(&id);
        let Some(runs) = self.runs(&id) else {
            return;
        };
        let answer = runs.call("wb_project_claude_trust", json!({ "projectId": id }));
        let task_id = id.clone();
        let task = cx.spawn(async move |this, cx| {
            let answer = trust_reply(answer).await;
            this.update(cx, |this, cx| {
                this.claude_trust.menu_reading.remove(&task_id);
                if let Ok(answer) = answer {
                    this.claude_trust.menu_answers.insert(task_id.clone());
                    this.claude_trust.read.insert(task_id, answer);
                }
                // Failure must redraw the retry action too.
                cx.notify();
            })
            .ok();
        });
        self.claude_trust.menu_reading.insert(id, task);
    }

    fn project_trust_saving(&self, ids: &[String]) -> bool {
        ids.iter().any(|id| self.claude_trust.saving.contains(id))
    }

    fn set_menu_project_trust(&mut self, ids: &[String], answered: &[String], trusted: bool, cx: &mut Context<Self>) {
        if self.project_trust_saving(ids) {
            return;
        }
        self.overlay.close_project_menu();
        let targets: Vec<_> = answered
            .iter()
            .filter_map(|id| self.runs(id).map(|runs| (id.clone(), runs)))
            .collect();
        if targets.len() == answered.len() {
            self.save_project_trust(targets, trusted, true, cx);
        } else {
            self.refuse_read_only(cx);
            cx.notify();
        }
    }

    pub(super) fn render_project_trust(
        &self,
        lead: &str,
        ids: &[String],
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let answered: Vec<_> = ids
            .iter()
            .filter(|id| self.claude_trust.menu_answers.contains(*id))
            .cloned()
            .collect();
        let answers = answered
            .iter()
            .filter_map(|id| self.claude_trust.read.get(id))
            .map(|answer| answer.trusted);
        let Some(action) = trust_row(self.project_trust_saving(ids), answers) else {
            if ids.is_empty() {
                return None;
            }
            let reading = ids.iter().any(|id| self.claude_trust.menu_reading.contains_key(id));
            let ids = ids.to_vec();
            return Some(
                trust_row_element(
                    Lucide::Shield,
                    tr(if reading {
                        "Checking trust…"
                    } else {
                        "Trust unavailable. Retry"
                    }),
                    palette.icon,
                )
                .debug_selector(|| "project-trust-retry".into())
                .when(reading, |row| row.cursor_default().opacity(0.6))
                .when(!reading, |row| {
                    row.cursor_pointer().hover(|style| menu_item_hover(style, palette))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if !reading {
                        this.read_project_menu_trust(&ids, cx);
                    }
                }))
                .into_any_element(),
            );
        };
        let (icon, color) = match action {
            TrustRow::Saving => {
                return Some(
                    trust_row_element(Lucide::Shield, tr(action.label()), palette.icon)
                        .debug_selector(|| "project-trust".into())
                        .cursor_default()
                        .opacity(0.6)
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .into_any_element(),
                );
            }
            TrustRow::Trust => (Lucide::ShieldAlert, palette.warning),
            TrustRow::Untrust => (Lucide::ShieldOff, palette.icon),
        };
        let trusted = action.writes()?;
        let ids = ids.to_vec();

        let state = window.use_keyed_state(
            SharedString::from(format!("project-trust-focus-{lead}")),
            cx,
            |window, cx| {
                let handle = cx.focus_handle().tab_stop(true);
                let on_focus = cx.on_focus(&handle, window, |_, _, cx| cx.notify());
                let on_blur = cx.on_blur(&handle, window, |_, _, cx| cx.notify());
                RowFocus {
                    handle,
                    _listeners: [on_focus, on_blur],
                }
            },
        );
        let row = state.read(cx);
        let focused = row.handle.is_focused(window);
        Some(
            trust_row_element(icon, tr(action.label()), color)
                .cursor_pointer()
                .hover(|style| menu_item_hover(style, palette))
                .debug_selector(move || {
                    if focused {
                        "project-trust-focused"
                    } else {
                        "project-trust"
                    }
                    .into()
                })
                .track_focus(&row.handle)
                .tab_index(0)
                .focus_visible(|style| menu_item_hover(style, palette))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.set_menu_project_trust(&ids, &answered, trusted, cx);
                }))
                .into_any_element(),
        )
    }

    /// Read the projects' Memory choices as the menu opens (`project_memory_menu.rs`).
    pub(super) fn read_project_menu_memory(&mut self, ids: &[String], cx: &mut Context<Self>) {
        self.claude_trust.memory.menu_ids = ids.to_vec();
        self.claude_trust.memory.reading.clear();
        self.claude_trust.memory.answered.clear();
        for id in ids {
            self.read_project_memory(id, cx);
        }
    }

    /// Read project `id`'s Memory choice: the menu's row and Project settings › This computer show it.
    pub(super) fn read_project_memory(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.claude_trust.memory.saving.contains(id) {
            return;
        }
        let Some(runs) = self.runs(id) else {
            return;
        };
        let answer = runs.call("wb_project_memory_sharing", json!({ "projectId": id }));
        let task_id = id.to_string();
        let task = cx.spawn(async move |this, cx| {
            let answer = sharing_reply(answer).await;
            this.update(cx, |this, cx| {
                this.claude_trust.memory.reading.remove(&task_id);
                if let Ok(sharing) = answer {
                    this.claude_trust.memory.answered.insert(task_id.clone());
                    this.claude_trust.memory.read.insert(task_id, sharing);
                    cx.notify();
                }
            })
            .ok();
        });
        self.claude_trust.memory.reading.insert(id.to_string(), task);
    }

    pub(super) fn save_project_memory(&mut self, ids: &[String], sharing: Sharing, cx: &mut Context<Self>) {
        let menu = &self.claude_trust.memory;
        if ids.iter().any(|id| menu.saving.contains(id)) {
            return;
        }
        let changed: Vec<_> = ids
            .iter()
            .filter(|id| menu.answered.contains(*id) && menu.read.get(*id) != Some(&sharing))
            .collect();
        if changed.is_empty() {
            return;
        }
        self.overlay.close_project_menu();
        let targets: Vec<_> = changed
            .iter()
            .filter_map(|id| self.runs(id).map(|runs| ((*id).clone(), runs)))
            .collect();
        if targets.len() != changed.len() {
            self.refuse_read_only(cx);
            cx.notify();
            return;
        }
        let replies = targets
            .into_iter()
            .map(|(id, runs)| {
                self.claude_trust.memory.saving.insert(id.clone());
                let reply = runs.call(
                    "wb_project_memory_sharing_set",
                    json!({ "projectId": id, "sharing": sharing }),
                );
                async move { (id, sharing_reply(reply).await) }
            })
            .collect::<Vec<_>>();
        cx.spawn(async move |this, cx| {
            let results = join_all(replies).await;
            this.update(cx, |this, cx| {
                for (id, result) in results {
                    this.claude_trust.memory.saving.remove(&id);
                    match result {
                        Ok(saved) => {
                            this.claude_trust.memory.read.insert(id, saved);
                            // Notes never move on their own: say so, and where to move them.
                            this.composer.pass_note(
                                tr("Move existing notes in Settings › This computer › Shared memory."),
                                cx,
                            );
                        }
                        Err(error) => {
                            let note = tr("Memory did not change: {error}").replace("{error}", &error);
                            this.composer.pass_note(note, cx);
                        }
                    }
                }
                if this.overlay.project_menu().is_some() {
                    let ids = this.claude_trust.memory.menu_ids.clone();
                    this.read_project_menu_memory(&ids, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// The projects' Memory choices as read, once every answer is in hand.
    fn project_memory_choices(&self, ids: &[String]) -> Vec<Sharing> {
        let menu = &self.claude_trust.memory;
        ids.iter()
            .filter(|id| menu.answered.contains(*id))
            .filter_map(|id| menu.read.get(id).copied())
            .collect()
    }

    /// The Memory row: "Memory", its value and a chevron that opens the choices. None until a choice has been read.
    pub(super) fn render_project_memory(
        &self,
        ids: &[String],
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if ids.is_empty() {
            return None;
        }
        if ids.iter().any(|id| self.claude_trust.memory.saving.contains(id)) {
            return Some(
                menu_row_with_icon_color("project-memory-saving", Lucide::Brain, tr("Saving…"), palette.icon)
                    .debug_selector(|| "project-memory-saving".into())
                    .cursor_default()
                    .opacity(0.6)
                    .on_click(|_, _, cx| cx.stop_propagation()),
            );
        }
        let value = value_label(&self.project_memory_choices(ids))?;
        let label = div().flex_1().min_w(px(0.)).truncate().child(tr("Memory"));
        Some(
            menu_row_with_icon_color("project-memory", Lucide::Brain, label, palette.icon)
                .debug_selector(|| "project-memory".into())
                .cursor_pointer()
                .hover(|style| menu_item_hover(style, palette))
                .child(
                    div()
                        .debug_selector(|| "project-memory-value".into())
                        .child(hint(tr(value), palette)),
                )
                .child(glyph(Lucide::ChevronRight, palette.faint).size(px(14.)))
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.claude_trust.memory.page = true;
                    cx.notify();
                })),
        )
    }

    /// The Memory choices, in the menu's place: a way back, then each choice with its radio and what it does. Picking
    /// the current choice only closes the menu.
    pub(super) fn render_project_memory_page(
        &self,
        ids: &[String],
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let choices = self.project_memory_choices(ids);
        let back = menu_row_with_icon_color("project-memory-back", Lucide::ChevronLeft, tr("Memory"), palette.icon)
            .debug_selector(|| "project-memory-back".into())
            .cursor_pointer()
            .hover(|style| menu_item_hover(style, palette))
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.claude_trust.memory.page = false;
                cx.notify();
            }));
        v_flex()
            .debug_selector(|| "project-memory-page".into())
            .child(back)
            .children(CHOICES.map(|(sharing, id, label, detail)| {
                let ids = ids.to_vec();
                let on = selected(&choices, sharing);
                h_flex()
                    .id(id)
                    .debug_selector(move || if on { format!("{id}-selected") } else { id.to_string() })
                    .items_start()
                    .gap(px(8.))
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(crate::tokens::radius::CONTROL))
                    .cursor_pointer()
                    .hover(|style| menu_item_hover(style, palette))
                    .child(div().pt(px(2.)).child(radio(on, palette)))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .child(tr(label))
                            .child(div().text_size(px(12.)).text_color(palette.muted).child(tr(detail))),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if on {
                            this.overlay.close_project_menu();
                            cx.notify();
                        } else {
                            this.save_project_memory(&ids, sharing, cx);
                        }
                    }))
            }))
    }
}

fn trust_row_element(icon: Lucide, label: SharedString, color: Hsla) -> Stateful<Div> {
    let text = div().debug_selector(|| label.to_string()).child(label);
    menu_row_with_icon_color("project-trust", icon, text, color)
}

#[cfg(test)]
#[path = "project_trust_menu_tests.rs"]
mod tests;
