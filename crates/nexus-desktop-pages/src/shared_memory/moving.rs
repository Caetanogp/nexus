//! Move or copy notes to Shared or one repository.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_agent_memory::{Destination, Scope, scope_label};
use uuid::Uuid;

use super::view::pill;
use super::{RepositoryRequest, SharedMemory, Update, bulk::note_batch, notes_word};
use crate::palette::Palette;
use crate::ui;

enum Notes {
    One(Uuid),
    Selected { copy: bool },
}

pub(super) struct Moving {
    notes: Notes,
    pub to: Option<Destination>,
}

impl Moving {
    pub(super) fn is_bulk(&self) -> bool {
        matches!(self.notes, Notes::Selected { .. })
    }
}

fn is_at_destination(scope: &Scope, destination: &Destination) -> bool {
    match (scope, destination) {
        (Scope::Repository(key), Destination::Repository(other)) => key == other,
        (Scope::Shared | Scope::Personal, Destination::AllProjects) => true,
        _ => false,
    }
}

impl SharedMemory {
    pub(super) fn start_moving(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.open_transfer(Notes::One(id), cx);
    }

    pub(super) fn start_bulk_transfer(&mut self, copy: bool, cx: &mut Context<Self>) {
        if !self.selected_notes.is_empty() {
            self.open_transfer(Notes::Selected { copy }, cx);
        }
    }

    fn open_transfer(&mut self, notes: Notes, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.moving = Some(Moving { notes, to: None });
        self.editor = None;
        self.confirming_forget = None;
        cx.notify();
    }

    /// Move (or copy) the note under the store lock; the page reads the notes again after.
    pub(super) fn finish_moving(&mut self, copy: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(Moving { notes, to: Some(to) }) = self.moving.take() else {
            return;
        };
        let done = if copy { "Copied" } else { "Moved" };
        match notes {
            Notes::One(id) => self.operate(
                move |store, _| {
                    let note = transfer_note(store, id, &to, copy)?
                        .ok_or_else(|| std::io::Error::other("That note was not found."))?;
                    Ok(Some(format!("{done} the note to {}.", scope_label(&note.scope).title)))
                },
                cx,
            ),
            Notes::Selected { copy } => {
                let ids: Vec<_> = self
                    .snapshot
                    .entries
                    .iter()
                    .filter(|row| {
                        self.selected_notes.contains(&row.entry.id) && !is_at_destination(&row.entry.scope, &to)
                    })
                    .map(|row| row.entry.id)
                    .collect();
                let already_there = self.selected_notes.len() - ids.len();
                self.clear_note_selection();
                self.operate(
                    move |store, _| {
                        let scope = match &to {
                            Destination::AllProjects => Scope::Shared,
                            Destination::Repository(key) => Scope::Repository(key.clone()),
                        };
                        let destination = format!(" to {}", scope_label(&scope).title);
                        let (done, action) = if copy { ("Copied", "copied") } else { ("Moved", "moved") };
                        let mut message = note_batch(&ids, done, action, &destination, |id| {
                            transfer_note(store, id, &to, copy).map(|entry| entry.is_some())
                        })?;
                        if already_there > 0 {
                            let verb = if already_there == 1 { "was" } else { "were" };
                            message.push_str(&format!(
                                " {already_there} {} {verb} already there.",
                                notes_word(already_there)
                            ));
                        }
                        Ok(Some(message))
                    },
                    cx,
                );
            }
        }
    }

    pub(super) fn moving_panel(&self, bulk: bool, palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let moving = self.moving.as_ref().filter(|moving| moving.is_bulk() == bulk)?;
        let (description, copy_only, move_only) = match moving.notes {
            Notes::One(id) => {
                let row = self.snapshot.entries.iter().find(|row| row.entry.id == id)?;
                (format!("Choose where to move or copy “{}”.", row.preview), false, false)
            }
            Notes::Selected { copy } => {
                let action = if copy { "copy" } else { "move" };
                let count = self.selected_notes.len();
                (
                    format!("Choose where to {action} {count} {}.", notes_word(count)),
                    copy,
                    !copy,
                )
            }
        };
        let has_other = |destination: &Destination| {
            self.snapshot.entries.iter().any(|row| {
                let included = match moving.notes {
                    Notes::One(id) => row.entry.id == id,
                    Notes::Selected { .. } => self.selected_notes.contains(&row.entry.id),
                };
                included && !is_at_destination(&row.entry.scope, destination)
            })
        };
        let choice = |id: SharedString, text: String, to: Destination, cx: &mut Context<Self>| {
            let picked = moving.to.as_ref() == Some(&to);
            pill(id.clone(), text, picked, palette)
                .debug_selector(move || id.to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(moving) = this.moving.as_mut() {
                        moving.to = Some(to.clone());
                        cx.notify();
                    }
                }))
        };
        let mut places = h_flex().flex_wrap().gap_2();
        if has_other(&Destination::AllProjects) {
            places = places.child(choice(
                "memory-move-all".into(),
                "Shared".into(),
                Destination::AllProjects,
                cx,
            ));
        }
        for (index, repository) in self.snapshot.repositories.iter().enumerate() {
            let to = Destination::Repository(repository.key.clone());
            if !has_other(&to) {
                continue;
            }
            places = places.child(choice(
                format!("memory-move-{index}").into(),
                repository.title.clone(),
                to,
                cx,
            ));
        }
        let ready = moving.to.as_ref().is_some_and(has_other) && !self.busy;
        let action = |id: &'static str, text: &'static str, copy: bool, cx: &mut Context<Self>| {
            let button = if copy {
                ui::ghost_button(id, text, palette)
            } else {
                ui::button(id, text, palette)
            };
            button
                .debug_selector(move || id.into())
                .when(!ready, |button| button.opacity(0.5))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if ready {
                        this.finish_moving(copy, cx);
                    }
                }))
        };
        Some(
            v_flex()
                .gap_2()
                .child(ui::footnote(description, palette))
                .child(
                    places.child(
                        ui::ghost_button("memory-move-folder", "Choose folder…", palette)
                            .debug_selector(|| "memory-move-folder".into())
                            .when(self.busy, |button| button.opacity(0.5))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.busy {
                                    this.browse_repository(
                                        |this, folder, cx| {
                                            this.run(
                                                RepositoryRequest::AddDestination(folder),
                                                |_, _| Ok(Update::Finished(None)),
                                                cx,
                                            )
                                        },
                                        cx,
                                    );
                                }
                            })),
                    ),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .when(!copy_only, |row| row.child(action("memory-move", "Move", false, cx)))
                        .when(!move_only, |row| row.child(action("memory-copy", "Copy", true, cx)))
                        .child(
                            ui::ghost_button("memory-move-cancel", "Cancel", palette).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.moving = None;
                                    cx.notify();
                                },
                            )),
                        ),
                ),
        )
    }
}

fn transfer_note(
    store: &nexus_agent_memory::Store,
    id: Uuid,
    to: &Destination,
    copy: bool,
) -> std::io::Result<Option<nexus_agent_memory::Entry>> {
    if copy {
        store.copy_to(id, to)
    } else {
        store.move_to(id, to)
    }
}
