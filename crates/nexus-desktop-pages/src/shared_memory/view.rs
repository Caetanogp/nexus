use gpui_kit::component::input::Textarea;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_agent_memory::{Scope, scope_label};

use super::filter::{self, Filter, RepositoryPill};
use super::{ForgetConfirmation, MemoryRow, SharedMemory, notes_word};
use crate::palette::Palette;
use crate::{palette, ui};

const ROW_HEIGHT: f32 = 54.;
const VISIBLE_ROWS: usize = 8;

impl Render for SharedMemory {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(cx);
        let enabled = self.snapshot.enabled;
        let switch = ui::switch("shared-memory", enabled, self.busy || self.store.is_err(), palette)
            .debug_selector(|| "shared-memory-switch".into())
            .on_click(cx.listener(|this, _, _, cx| {
                if !this.busy && this.store.is_ok() {
                    this.toggle(cx);
                }
            }));
        let setting = ui::setting_row(
            "Shared memory",
            "Share notes for all projects and for each repository between local coding-agent sessions.",
            switch,
            palette,
        );

        v_flex()
            .w_full()
            .gap_3()
            .child(ui::group([Some(setting.into_any_element())], palette))
            .when(!enabled && self.store.is_ok(), |page| {
                page.child(ui::footnote(
                    "Shared memory is off. Turn it on to see and add notes.",
                    palette,
                ))
            })
            .when(self.confirming_off, |page| page.child(self.turn_off(palette, cx)))
            .when(enabled, |page| {
                page.child(self.exchange_controls(palette, cx))
                    .child(self.entry_controls(palette, cx))
                    .when_some(self.gone_repositories(palette, cx), |page, gone| page.child(gone))
                    .when_some(self.project_list(palette, cx), |page, list| page.child(list))
            })
            .when_some(self.project_memory(palette, cx), |page, list| page.child(list))
            .when(self.snapshot.skipped > 0, |page| {
                page.child(ui::footnote(
                    format!("Skipped {} unreadable note file(s).", self.snapshot.skipped),
                    palette,
                ))
            })
            .when_some(self.error.clone(), |page, error| {
                page.child(ui::error_line(error, palette))
            })
            .when_some(self.notice.clone(), |page, notice| {
                page.child(ui::footnote(notice, palette))
            })
    }
}

/// A filter pill: a chip with a hairline border.
pub(super) fn pill(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    picked: bool,
    palette: Palette,
) -> Stateful<Div> {
    ui::chip(id, text, picked, palette)
        .border_1()
        .border_color(palette.border)
}

impl SharedMemory {
    fn turn_off(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        v_flex()
            .gap_2()
            .child(ui::footnote(
                "Export your notes before turning off shared memory.",
                palette,
            ))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        ui::button("memory-export-first", "Export and turn off", palette)
                            .on_click(cx.listener(|this, _, _, cx| this.export_markdown(true, cx))),
                    )
                    .child(
                        ui::button("memory-turn-off", "Turn off", palette)
                            .on_click(cx.listener(|this, _, _, cx| this.set_enabled(false, cx))),
                    )
                    .child(
                        ui::ghost_button("memory-stay-on", "Cancel", palette).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.confirming_off = false;
                                cx.notify();
                            },
                        )),
                    ),
            )
    }

    fn confirm_forget_all(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        v_flex()
            .gap_2()
            .child(ui::footnote(
                filter::forget_all_question(&self.snapshot.counts, self.snapshot.skipped),
                palette,
            ))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        ui::ghost_button("memory-keep-all", "Cancel", palette).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.confirming_forget = None;
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        ui::button("memory-confirm-forget-all", "Forget all notes", palette)
                            .debug_selector(|| "memory-confirm-forget-all".into())
                            .on_click(cx.listener(|this, _, _, cx| this.forget_all(cx))),
                    ),
            )
    }

    /// All notes · Shared · each repository, and Choose folder.
    fn filters(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let choice = |id: SharedString, text: String, filter: Filter, cx: &mut Context<Self>| {
            let picked = self.filter == filter;
            pill(id.clone(), text, picked, palette)
                .debug_selector(move || id.to_string())
                .on_click(cx.listener(move |this, _, _, cx| this.pick_filter(filter.clone(), cx)))
        };
        let mut row = h_flex()
            .flex_wrap()
            .gap_2()
            .mb(px(8.))
            .child(choice("memory-filter-all".into(), "All notes".into(), Filter::All, cx))
            .child(choice(
                "memory-filter-personal".into(),
                "Shared".into(),
                Filter::AllProjects,
                cx,
            ));
        for (index, repository) in self.snapshot.repositories.iter().enumerate() {
            row = row.child(choice(
                format!("memory-filter-{index}").into(),
                repository.title.clone(),
                Filter::Repository(repository.key.clone()),
                cx,
            ));
        }
        let row = row.when(!matches!(self.filter, Filter::Repository(_)), |row| {
            row.child(self.choose_folder_button(palette, cx))
        });
        // A repository with no origin reads as a folder; say what its notes cover.
        let covers = match &self.filter {
            Filter::Repository(key) => {
                let label = scope_label(&Scope::Repository(key.clone()));
                label.detail.map(|detail| format!("{}: {detail}.", label.title))
            }
            Filter::All | Filter::AllProjects => None,
        };
        v_flex()
            .child(row)
            .child(self.exchange_scope_line(palette, cx))
            .when_some(covers, |column, covers| {
                column.child(ui::footnote(covers, palette).mb(px(8.)))
            })
    }

    fn entry_controls(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let count = self.visible.len();
        let head = ui::group_head("Notes", palette)
            .when(self.editor.is_none(), |head| {
                head.child(
                    ui::primary_button("memory-add", "Add note", palette)
                        .debug_selector(|| "memory-add".into())
                        .on_click(cx.listener(|this, _, window, cx| this.open_editor(None, String::new(), window, cx))),
                )
            })
            .child(
                ui::ghost_button("memory-refresh", "Refresh", palette)
                    .on_click(cx.listener(|this, _, _, cx| this.operate(|_, _| Ok(None), cx))),
            )
            .child(
                ui::ghost_button("memory-forget-all", "Forget all", palette)
                    .debug_selector(|| "memory-forget-all".into())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.busy {
                            this.ask_forget_all(cx);
                        }
                    })),
            );
        let mut list = v_flex()
            .child(head)
            .child(self.filters(palette, cx))
            .when(self.confirming_forget == Some(ForgetConfirmation::All), |list| {
                list.child(self.confirm_forget_all(palette, cx))
            })
            .when(count == 0, |list| {
                list.child(ui::footnote(filter::empty_text(&self.filter), palette))
            });
        if count > 0 {
            list = list.child(self.bulk_controls(palette, cx));
            let overflow = count > VISIBLE_ROWS;
            let entries = uniform_list(
                "memory-entries",
                count,
                cx.processor(move |this, rows: std::ops::Range<usize>, _, cx| {
                    rows.filter_map(|index| this.visible.get(index))
                        .filter_map(|index| this.snapshot.entries.get(*index))
                        .map(|row| this.entry_row(row, palette, cx))
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.entries_scroll)
            .h(px(ROW_HEIGHT * count.min(VISIBLE_ROWS) as f32))
            .when(overflow, |entries| entries.pr_3());
            list = list.child(div().relative().child(entries).when(overflow, |pane| {
                pane.child(
                    div()
                        .absolute()
                        .inset_0()
                        .debug_selector(|| "memory-entries-scrollbar".into())
                        .child(
                            Scrollbar::vertical(&self.entries_scroll)
                                .id("memory-entries-scrollbar")
                                .mode(ScrollbarMode::Always)
                                .viewport_from_layout(),
                        ),
                )
            }));
        }
        if let Some((id, editor)) = &self.editor {
            let target = match id {
                Some(_) => None,
                None => Some(match self.filter.new_note_scope() {
                    Scope::Personal => "This note applies to all your projects.".to_string(),
                    scope => format!("This note applies to {}.", scope_label(&scope).title),
                }),
            };
            list =
                list.child(
                    v_flex()
                        .gap_2()
                        .when_some(target, |editor, target| editor.child(ui::footnote(target, palette)))
                        .child(Textarea::new(editor))
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    ui::primary_button("memory-save", "Save", palette)
                                        .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                                )
                                .child(ui::ghost_button("memory-edit-cancel", "Cancel", palette).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.editor = None;
                                        cx.notify();
                                    }),
                                )),
                        ),
                );
        }
        if let Some(panel) = self.moving_panel(false, palette, cx) {
            list = list.child(panel);
        }
        list
    }

    /// Repositories whose folder is gone from this computer: forget their notes, or point them at a folder.
    fn gone_repositories(&self, palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let gone: Vec<&RepositoryPill> = self
            .snapshot
            .repositories
            .iter()
            .filter(|pill| pill.gone && pill.notes > 0)
            .collect();
        if gone.is_empty() {
            return None;
        }
        let rows = gone.into_iter().enumerate().map(|(index, repository)| {
            let key = repository.key.clone();
            let confirming = self.confirming_forget == Some(ForgetConfirmation::Repository(key.clone()));
            let detail = format!(
                "{} {}. Choose its folder to keep them, or forget them.",
                repository.notes,
                notes_word(repository.notes)
            );
            let reconnect_key = key.clone();
            let actions = h_flex()
                .gap_2()
                .child(
                    ui::ghost_button(
                        SharedString::from(format!("memory-gone-choose-{index}")),
                        "Choose folder",
                        palette,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.busy {
                            this.reconnect(reconnect_key.clone(), cx);
                        }
                    })),
                )
                .map(|actions| {
                    if confirming {
                        actions.child(
                            ui::button(
                                SharedString::from(format!("memory-gone-confirm-{index}")),
                                format!("Forget {} {}", repository.notes, notes_word(repository.notes)),
                                palette,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| this.forget_repository(key.clone(), cx))),
                        )
                    } else {
                        actions.child(
                            ui::ghost_button(
                                SharedString::from(format!("memory-gone-forget-{index}")),
                                "Forget",
                                palette,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.confirming_forget = Some(ForgetConfirmation::Repository(key.clone()));
                                cx.notify();
                            })),
                        )
                    }
                });
            Some(ui::setting_row(repository.title.clone(), detail, actions, palette).into_any_element())
        });
        Some(
            v_flex()
                .child(ui::group_head("Not found on this computer", palette))
                .child(ui::group(rows.collect::<Vec<_>>(), palette)),
        )
    }

    fn entry_row(&self, row: &MemoryRow, palette: Palette, cx: &mut Context<Self>) -> Div {
        let id = row.entry.id;
        let confirming = self.confirming_forget == Some(ForgetConfirmation::Entry(id));
        ui::row(palette)
            .h(px(ROW_HEIGHT))
            .w_full()
            .child(self.note_checkbox(id, &row.preview, palette, cx))
            .child(ui::two_lines(row.preview.clone(), row.detail.clone(), palette).flex_1())
            .when(!confirming, |row| {
                row.child(
                    ui::ghost_button(SharedString::from(format!("edit-{id}")), "Edit", palette)
                        .on_click(cx.listener(move |this, _, window, cx| this.edit(id, window, cx))),
                )
                .child(
                    ui::ghost_button(SharedString::from(format!("move-{id}")), "Move…", palette)
                        .on_click(cx.listener(move |this, _, _, cx| this.start_moving(id, cx))),
                )
                .child(
                    ui::ghost_button(SharedString::from(format!("forget-{id}")), "Forget", palette).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.confirming_forget = Some(ForgetConfirmation::Entry(id));
                            cx.notify();
                        }),
                    ),
                )
            })
            .when(confirming, |row| {
                row.child(
                    ui::ghost_button(SharedString::from(format!("cancel-{id}")), "Cancel", palette).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.confirming_forget = None;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    ui::button(SharedString::from(format!("confirm-{id}")), "Forget note", palette)
                        .on_click(cx.listener(move |this, _, _, cx| this.forget(id, cx))),
                )
            })
    }
}
