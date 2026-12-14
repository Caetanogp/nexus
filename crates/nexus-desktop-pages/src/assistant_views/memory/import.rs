//! Import memory: the sheet over Memory, in three steps. Choose a way in (another assistant's answer, a Markdown or
//! text file, or a Nexus export); paste the answer; then review each note, which starts undecided, and add the ones
//! kept. After the import, a bar under the header says what was added and offers Undo.
//!
//! The text is read and sorted on this computer by `nexus_desktop_core::agent_memory_import`, which owns every word
//! and rule here. This file only draws and sends.

use std::path::PathBuf;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::Textarea;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::super::super::ui;
use super::super::{call, modal, pill, primary_pill, quiet, quiet_pill, sheet};
use super::MemoryPage;
use crate::palette::Palette;
use nexus_desktop_core::agent_memory as memory;
use nexus_desktop_core::agent_memory_import::{self as words, Decision, Origin, Prepared, Way};
use nexus_desktop_models::agent::Call;

/// Where the sheet is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Choose,
    Paste,
    Review,
}

/// The open sheet's state.
pub struct Importing {
    pub step: Step,
    pub way: Way,
    pub origin: Origin,
    /// Candidate lines in the pasted text, counted as it changes.
    pub found: usize,
    pub prepared: Prepared,
    /// The row whose text is in the row editor.
    pub editing: Option<usize>,
    /// The sheet's last problem or note, in words.
    pub said: Option<String>,
    pub sending: bool,
}

impl Importing {
    fn new() -> Importing {
        Importing {
            step: Step::Choose,
            way: Way::Paste,
            origin: Origin::Assistant,
            found: 0,
            prepared: Prepared::default(),
            editing: None,
            said: None,
            sending: false,
        }
    }
}

/// The bar under the header after an import.
pub struct Bar {
    pub id: String,
    pub text: String,
    pub undone: bool,
}

impl MemoryPage {
    fn notes(&self) -> &[memory::Note] {
        self.view.as_ref().map_or(&[], |view| view.notes.as_slice())
    }

    pub fn open_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuse_if_locked(cx) {
            return;
        }
        self.import = Some(Importing::new());
        self.paste.update(cx, |state, cx| state.set_value("", window, cx));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn close_import(&mut self, cx: &mut Context<Self>) {
        self.import = None;
        self._file = None;
        cx.notify();
    }

    fn with_import(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Importing)) {
        if let Some(import) = &mut self.import {
            change(import);
            cx.notify();
        }
    }

    pub fn choose_way(&mut self, way: Way, cx: &mut Context<Self>) {
        self.with_import(cx, |import| {
            import.way = way;
            import.said = None;
        });
    }

    /// Step one's Continue: the paste step, or the file picker.
    fn continue_from_choice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(way) = self.import.as_ref().map(|import| import.way) else {
            return;
        };
        match way {
            Way::Paste => {
                self.with_import(cx, |import| import.step = Step::Paste);
                self.paste.update(cx, |state, cx| state.focus(window, cx));
            }
            Way::File | Way::Export => self.pick_import_file(way, window, cx),
        }
    }

    fn pick_import_file(&mut self, way: Way, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        self._file = Some(cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let bytes = cx.background_spawn(async move { read_capped(path, way) }).await;
            this.update(cx, |page, cx| page.read_picked(bytes, way, cx)).ok();
        }));
    }

    /// A picked file's bytes: a text file or an export, sorted into rows.
    pub fn read_picked(&mut self, bytes: Result<Vec<u8>, String>, way: Way, cx: &mut Context<Self>) {
        let existing = self.notes().to_vec();
        let read = bytes.and_then(|bytes| match way {
            Way::Export => words::read_export(&bytes)
                .map(|view| (Origin::Nexus, words::prepare_export(&view, &existing)))
                .map_err(|error| error.to_string()),
            _ => words::read_text_file(&bytes)
                .map(|text| (Origin::File, words::prepare_text(&text, &existing)))
                .map_err(|error| error.to_string()),
        });
        self.with_import(cx, |import| match read {
            Ok((origin, prepared)) => {
                import.origin = origin;
                import.prepared = prepared;
                import.step = Step::Review;
                import.said = None;
            }
            Err(error) => import.said = Some(error),
        });
    }

    pub(super) fn paste_changed(&mut self, cx: &mut Context<Self>) {
        let found = words::candidate_lines(&self.paste.read(cx).value()).len();
        self.with_import(cx, |import| import.found = found);
    }

    pub fn review_paste(&mut self, cx: &mut Context<Self>) {
        let text = self.paste.read(cx).value().to_string();
        let prepared = words::prepare_text(&text, self.notes());
        self.with_import(cx, |import| {
            import.prepared = prepared;
            import.step = Step::Review;
            import.said = None;
        });
    }

    /// The row editor's text goes back into its row.
    fn commit_edit(&mut self, cx: &mut Context<Self>) {
        let text = self.row_editor.read(cx).value().trim().to_string();
        if let Some(import) = &mut self.import
            && let Some(at) = import.editing.take()
            && let Some(row) = import.prepared.rows.get_mut(at)
        {
            row.text = text;
            row.decision = if row.can_keep() { Decision::Keep } else { Decision::Edit };
        }
    }

    pub fn decide(&mut self, at: usize, decision: Decision, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_edit(cx);
        let Some(import) = &mut self.import else { return };
        let Some(row) = import.prepared.rows.get_mut(at) else {
            return;
        };
        if row.known || (decision == Decision::Keep && !row.can_keep()) {
            return;
        }
        row.decision = decision;
        if decision == Decision::Edit {
            import.editing = Some(at);
            let text = row.text.clone();
            self.row_editor.update(cx, |state, cx| {
                state.set_value(text, window, cx);
                state.focus(window, cx);
            });
        }
        cx.notify();
    }

    fn done_editing(&mut self, cx: &mut Context<Self>) {
        self.commit_edit(cx);
        cx.notify();
    }

    fn next_kind(&mut self, at: usize, cx: &mut Context<Self>) {
        self.with_import(cx, |import| {
            if let Some(row) = import.prepared.rows.get_mut(at) {
                let now = words::KIND_CHOICES
                    .iter()
                    .position(|kind| *kind == row.kind.as_deref())
                    .unwrap_or(words::KIND_CHOICES.len() - 1);
                row.kind = words::KIND_CHOICES[(now + 1) % words::KIND_CHOICES.len()].map(String::from);
            }
        });
    }

    fn set_origin(&mut self, origin: Origin, cx: &mut Context<Self>) {
        self.with_import(cx, |import| import.origin = origin);
    }

    fn copy(&mut self, text: String, said: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let said = said.to_string();
        self.with_import(cx, |import| import.said = Some(said));
    }

    /// Add the kept rows.
    pub fn send_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuse_if_locked(cx) {
            self.import = None;
            return;
        }
        self.commit_edit(cx);
        let Some(import) = &mut self.import else { return };
        let Some(made) = Call::import_memory(import.origin, &import.prepared.rows) else {
            return;
        };
        if import.sending {
            return;
        }
        import.sending = true;
        import.said = None;
        let sent = words::kept_rows(&import.prepared.rows);
        let (held, dropped) = (import.prepared.held.len(), import.prepared.dropped);
        self._import = Some(call(&self.ctx, made, window, cx, move |page, reply, window, cx| {
            if let Some(import) = &mut page.import {
                import.sending = false;
            }
            let imported = reply
                .ok()
                .then(|| reply.body.as_ref().and_then(words::imported_of))
                .flatten();
            match imported {
                Some(done) => {
                    page.import = None;
                    page.bar = Some(Bar {
                        text: words::imported_text(done.added.len(), &done.from, held, dropped),
                        id: done.id,
                        undone: false,
                    });
                    page.refresh(window, cx);
                }
                None => {
                    let status = if reply.ok() { 502 } else { reply.status };
                    let refused = words::refused_of(status, reply.body.as_ref());
                    let row = match &refused {
                        words::Refused::Note { index: Some(index), .. } => sent.get(*index).map(|at| at + 1),
                        _ => None,
                    };
                    let text = words::refused_text(&refused, row);
                    if let Some(import) = &mut page.import {
                        import.step = Step::Review;
                        import.said = Some(text);
                    }
                }
            }
        }));
        cx.notify();
    }

    /// Undo this import: every note it added goes.
    pub fn undo_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(made) = self.bar.as_ref().and_then(|bar| Call::forget_import(&bar.id)) else {
            return;
        };
        if self.working {
            return;
        }
        self.working = true;
        self.refused = None;
        self._change = Some(call(&self.ctx, made, window, cx, |page, reply, window, cx| {
            page.working = false;
            if reply.ok() {
                let count = reply
                    .body
                    .as_ref()
                    .and_then(|body| body.get("forgotten"))
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0);
                if let Some(bar) = &mut page.bar {
                    bar.text = words::undone_text(count);
                    bar.undone = true;
                }
                page.refresh(window, cx);
            } else {
                page.refused = Some(memory::memory_change_problem(reply.status, reply.body.as_ref()));
            }
        }));
        cx.notify();
    }

    /// Read the memory again.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._read = call(
            &self.ctx,
            Call::Memory,
            window,
            cx,
            |page: &mut MemoryPage, reply, _, _| page.read(reply),
        );
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn importing(&self) -> Option<&Importing> {
        self.import.as_ref()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn bar_text(&self) -> Option<&str> {
        self.bar.as_ref().map(|bar| bar.text.as_str())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn paste_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.paste
            .update(cx, |state, cx| state.set_value(text.to_string(), window, cx));
        self.paste_changed(cx);
    }
}

/// A picked file's bytes, its size checked before it is read. The error never quotes the file.
fn read_capped(path: PathBuf, way: Way) -> Result<Vec<u8>, String> {
    let max = if way == Way::Export {
        words::EXPORT_MAX_BYTES
    } else {
        words::FILE_MAX_BYTES
    };
    match std::fs::metadata(&path) {
        Ok(meta) if meta.len() as usize > max => Err(words::ReadError::TooLarge.to_string()),
        Ok(_) => std::fs::read(&path).map_err(|_| "That file could not be read.".to_string()),
        Err(_) => Err("That file could not be read.".to_string()),
    }
}

fn title(text: impl Into<SharedString>, palette: Palette) -> Div {
    div().text_size(px(16.)).text_color(palette.strong).child(text.into())
}

fn small(text: impl Into<SharedString>, palette: Palette) -> Div {
    div().text_size(px(12.)).text_color(palette.faint).child(text.into())
}

impl MemoryPage {
    /// The sheet over the view, at its step.
    pub(super) fn import_sheet(&self, cx: &mut Context<Self>, palette: Palette) -> Option<Stateful<Div>> {
        let import = self.import.as_ref()?;
        let width = if import.step == Step::Review { 640. } else { 480. };
        let mut card = sheet("memory-import-sheet", &self.focus, width, palette).on_key_down(cx.listener(
            |page, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    page.close_import(cx);
                    cx.stop_propagation();
                }
            },
        ));
        card = match import.step {
            Step::Choose => self.choose_step(card, import, cx, palette),
            Step::Paste => self.paste_step(card, import, cx, palette),
            Step::Review => self.review_step(card, import, cx, palette),
        };
        Some(modal("memory-import-scrim", card, palette))
    }

    fn choose_step(
        &self,
        card: Stateful<Div>,
        import: &Importing,
        cx: &mut Context<Self>,
        palette: Palette,
    ) -> Stateful<Div> {
        let count = self.notes().len();
        let card = card.child(title(words::IMPORT_TITLE, palette));
        if words::room(count) == 0 {
            return self.full_state(card, count, cx, palette);
        }
        let choices = v_flex()
            .gap(px(6.))
            .children(Way::ALL.iter().enumerate().map(|(at, way)| {
                let way = *way;
                let picked = import.way == way;
                h_flex()
                    .id(("memory-import-way", at))
                    .gap(px(10.))
                    .p(px(10.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(if picked { palette.strong } else { palette.border })
                    .cursor_pointer()
                    .hover(|style| style.bg(palette.hover))
                    .child(ui::icon(
                        if picked { Lucide::CircleDot } else { Lucide::Circle },
                        palette.icon,
                    ))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(palette.foreground)
                                    .child(way.title()),
                            )
                            .child(small(way.detail(), palette)),
                    )
                    .on_click(cx.listener(move |page, _, _, cx| page.choose_way(way, cx)))
            }));
        card.child(quiet(words::IMPORT_LEDE, palette))
            .child(choices)
            .child(small(
                words::scope_line(self.moves.personal, &self.ctx.org_name),
                palette,
            ))
            .children(import.said.clone().map(|said| ui::error_line(said, palette)))
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(small(words::room_text(count), palette))
                    .child(div().flex_1())
                    .child(
                        pill("memory-import-cancel", "Cancel", palette)
                            .on_click(cx.listener(|page, _, _, cx| page.close_import(cx))),
                    )
                    .child(
                        primary_pill("memory-import-continue", "Continue", palette)
                            .on_click(cx.listener(|page, _, window, cx| page.continue_from_choice(window, cx))),
                    ),
            )
    }

    /// Memory is full: the notes that end soonest, each with Delete, and Show all notes.
    fn full_state(&self, card: Stateful<Div>, count: usize, cx: &mut Context<Self>, palette: Palette) -> Stateful<Div> {
        let notes = self.notes();
        let soonest = words::ending_soonest(notes, 3).into_iter().map(|at| {
            let note = &notes[at];
            let id = note.id.clone();
            let ends = words::ends_at(&note.created_at)
                .map(|end| format!("Ends {}", super::super::day(&end)))
                .unwrap_or_default();
            h_flex()
                .gap(px(8.))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .truncate()
                                .child(memory::note_lines(&note.text).join(" · ")),
                        )
                        .child(small(ends, palette)),
                )
                .child(
                    pill(("memory-import-full-delete", at), "Delete", palette)
                        .on_click(cx.listener(move |page, _, window, cx| page.forget(Some(id.clone()), window, cx))),
                )
        });
        card.child(
            div()
                .text_size(px(14.))
                .text_color(palette.foreground)
                .child(words::FULL_TITLE),
        )
        .child(quiet(words::full_text(count), palette))
        .child(v_flex().gap(px(8.)).children(soonest))
        .child(
            h_flex().gap(px(8.)).justify_end().child(
                pill("memory-import-show-all", "Show all notes", palette)
                    .on_click(cx.listener(|page, _, _, cx| page.close_import(cx))),
            ),
        )
    }

    fn paste_step(
        &self,
        card: Stateful<Div>,
        import: &Importing,
        cx: &mut Context<Self>,
        palette: Palette,
    ) -> Stateful<Div> {
        let assistants = ui::tabs(palette).children(Origin::ASSISTANTS.iter().enumerate().map(|(at, origin)| {
            let origin = *origin;
            ui::tab(
                ("memory-import-origin", at),
                origin.picker(),
                import.origin == origin,
                palette,
            )
            .on_click(cx.listener(move |page, _, _, cx| page.set_origin(origin, cx)))
        }));
        let found = import.found;
        card.child(title(words::PASTE_TITLE, palette))
            .child(div().text_size(px(13.)).child(words::PASTE_STEP_ONE))
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_start()
                    .p(px(10.))
                    .rounded(px(8.))
                    .bg(palette.hover)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .font_family(ui::MONO)
                            .text_size(px(12.))
                            .text_color(palette.muted)
                            .child(words::ASSISTANT_PROMPT),
                    )
                    .child(pill("memory-import-copy-prompt", "Copy", palette).on_click(cx.listener(
                        |page, _, _, cx| page.copy(words::ASSISTANT_PROMPT.into(), "Copied the prompt.", cx),
                    ))),
            )
            .child(div().text_size(px(13.)).child(words::PASTE_STEP_TWO))
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(small("It came from", palette))
                    .child(assistants),
            )
            .child(
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(8.))
                    .bg(palette.hover)
                    .text_size(px(13.))
                    .child(Textarea::new(&self.paste).appearance(false)),
            )
            .children(import.said.clone().map(|said| small(said, palette)))
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(small(words::found_text(found), palette))
                    .child(div().flex_1())
                    .child(
                        pill("memory-import-back", "Back", palette).on_click(cx.listener(|page, _, _, cx| {
                            page.with_import(cx, |import| {
                                import.step = Step::Choose;
                                import.said = None;
                            })
                        })),
                    )
                    .child(if found == 0 {
                        quiet_pill("memory-import-review", words::review_label(0), palette)
                    } else {
                        primary_pill("memory-import-review", words::review_label(found), palette)
                            .on_click(cx.listener(|page, _, _, cx| page.review_paste(cx)))
                    }),
            )
    }

    fn review_step(
        &self,
        card: Stateful<Div>,
        import: &Importing,
        cx: &mut Context<Self>,
        palette: Palette,
    ) -> Stateful<Div> {
        let rows = &import.prepared.rows;
        let mut list = v_flex()
            .id("memory-import-rows")
            .max_h(px(420.))
            .overflow_y_scroll()
            .gap(px(6.));
        for (at, row) in rows.iter().enumerate() {
            list = list.child(self.review_row(at, row, import.editing == Some(at), cx, palette));
        }
        if !import.prepared.held.is_empty() {
            list = list
                .child(
                    div()
                        .pt(px(8.))
                        .text_size(px(13.))
                        .text_color(palette.foreground)
                        .child(words::HELD_TITLE),
                )
                .child(small(words::HELD_TEXT, palette));
            for (at, line) in import.prepared.held.iter().enumerate() {
                let copied = line.clone();
                list = list.child(
                    h_flex()
                        .gap(px(8.))
                        .opacity(0.6)
                        .child(div().flex_1().min_w(px(0.)).text_size(px(13.)).child(line.clone()))
                        .child(pill(("memory-import-held-copy", at), "Copy", palette).on_click(
                            cx.listener(move |page, _, _, cx| page.copy(copied.clone(), "Copied the line.", cx)),
                        )),
                );
            }
        }
        let tally = words::tally(rows);
        let room = words::room(self.notes().len());
        let (room_line, over) = words::room_note(tally.keep, room);
        let can_add = tally.keep > 0 && !over && !import.sending;
        let add = if can_add {
            primary_pill("memory-import-add", words::add_label(tally.keep), palette)
                .on_click(cx.listener(|page, _, window, cx| page.send_import(window, cx)))
        } else {
            quiet_pill(
                "memory-import-add",
                if import.sending {
                    "Adding…".into()
                } else {
                    words::add_label(tally.keep)
                },
                palette,
            )
        };
        card.child(title(words::REVIEW_TITLE, palette))
            .when(rows.is_empty(), |card| {
                card.child(quiet("No notes to review.", palette))
            })
            .child(list)
            .when(import.prepared.dropped > 0, |card| {
                card.child(small(words::dropped_text(import.prepared.dropped), palette))
            })
            .children(import.said.clone().map(|said| ui::error_line(said, palette)))
            .child(small(words::tally_text(tally), palette))
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(if over {
                        ui::error_line(room_line, palette)
                    } else {
                        small(room_line, palette)
                    })
                    .child(div().flex_1())
                    .child(
                        pill("memory-import-cancel", "Cancel", palette)
                            .on_click(cx.listener(|page, _, _, cx| page.close_import(cx))),
                    )
                    .child(add),
            )
    }

    fn review_row(&self, at: usize, row: &words::Row, editing: bool, cx: &mut Context<Self>, palette: Palette) -> Div {
        let text: AnyElement = if editing {
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(4.))
                .child(
                    div()
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(8.))
                        .bg(palette.hover)
                        .text_size(px(13.))
                        .child(Textarea::new(&self.row_editor).appearance(false)),
                )
                .child(
                    h_flex().child(
                        pill(("memory-import-edit-done", at), "Done", palette)
                            .on_click(cx.listener(|page, _, _, cx| page.done_editing(cx))),
                    ),
                )
                .into_any_element()
        } else {
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .child(div().text_size(px(13.)).child(row.text.clone()))
                .when(row.known, |text| text.child(small(words::KNOWN_TEXT, palette)))
                .when(!row.known && row.too_long(), |text| {
                    text.child(ui::error_line(words::TOO_LONG_TEXT, palette))
                })
                .into_any_element()
        };
        let base = h_flex().w_full().gap(px(8.)).items_start().py(px(4.));
        if row.known {
            return base.opacity(0.5).child(text);
        }
        let kind = pill(
            ("memory-import-kind", at),
            words::kind_label(row.kind.as_deref()),
            palette,
        )
        .on_click(cx.listener(move |page, _, _, cx| page.next_kind(at, cx)));
        let can_keep = row.can_keep();
        let decisions = ui::tabs(palette).children(
            [
                (Decision::Keep, "Keep"),
                (Decision::Edit, "Edit"),
                (Decision::Skip, "Skip"),
            ]
            .into_iter()
            .enumerate()
            .map(|(k, (decision, label))| {
                let tab = ui::tab(
                    ("memory-import-decide", at * 3 + k),
                    label,
                    row.decision == decision,
                    palette,
                );
                if decision == Decision::Keep && !can_keep {
                    tab.opacity(0.5).cursor_default()
                } else {
                    tab.on_click(cx.listener(move |page, _, window, cx| page.decide(at, decision, window, cx)))
                }
            }),
        );
        base.child(kind).child(text).child(decisions)
    }

    /// The bar under the header after an import: what it added, and Undo.
    pub(super) fn import_bar(&self, cx: &mut Context<Self>, palette: Palette) -> Option<Div> {
        let bar = self.bar.as_ref()?;
        Some(
            h_flex()
                .gap(px(10.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(10.))
                .bg(palette.hover)
                .child(
                    div()
                        .flex_1()
                        .text_size(px(13.))
                        .text_color(palette.foreground)
                        .child(bar.text.clone()),
                )
                .when(!bar.undone, |row| {
                    row.child(if self.working {
                        quiet_pill("memory-import-undo", "Undo this import", palette)
                    } else {
                        pill("memory-import-undo", "Undo this import", palette)
                            .on_click(cx.listener(|page, _, window, cx| page.undo_import(window, cx)))
                    })
                })
                .child(
                    pill("memory-import-bar-close", "Close", palette).on_click(cx.listener(|page, _, _, cx| {
                        page.bar = None;
                        cx.notify();
                    })),
                ),
        )
    }
}
