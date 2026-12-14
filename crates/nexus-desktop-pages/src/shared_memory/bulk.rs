use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_agent_memory::Store;
use uuid::Uuid;

use super::{ForgetConfirmation, SharedMemory, notes_word};
use crate::palette::Palette;
use crate::ui;

impl SharedMemory {
    pub(super) fn visible_note_ids(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.visible.iter().map(|index| self.snapshot.entries[*index].entry.id)
    }

    fn close_bulk_controls(&mut self) {
        if self.moving.as_ref().is_some_and(super::moving::Moving::is_bulk) {
            self.moving = None;
        }
        if self.confirming_forget == Some(ForgetConfirmation::Selected) {
            self.confirming_forget = None;
        }
    }

    pub(super) fn select_all_notes(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.selected_notes = self.visible_note_ids().collect();
        self.close_bulk_controls();
        cx.notify();
    }

    fn toggle_note_selection(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if !self.selected_notes.remove(&id) {
            self.selected_notes.insert(id);
        }
        self.close_bulk_controls();
        cx.notify();
    }

    pub(super) fn clear_note_selection(&mut self) {
        self.close_bulk_controls();
        self.selected_notes.clear();
    }

    fn forget_selected_notes(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.confirming_forget != Some(ForgetConfirmation::Selected) {
            return;
        }
        let ids = self.selected_notes.iter().copied().collect::<Vec<_>>();
        self.clear_note_selection();
        self.operate(
            move |store, _| note_batch(&ids, "Forgot", "forgotten", "", |id| Store::forget_by_id(store, id)).map(Some),
            cx,
        );
    }

    pub(super) fn bulk_controls(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let count = self.selected_notes.len();
        let action = |id: &'static str, label, palette| {
            ui::ghost_button(id, label, palette)
                .debug_selector(move || id.into())
                .when(self.busy, |button| button.opacity(0.5))
        };
        let mut bar = h_flex().flex_wrap().gap_1().child(
            action("memory-select-all", "Select all", palette)
                .on_click(cx.listener(|this, _, _, cx| this.select_all_notes(cx))),
        );
        if count > 0 {
            bar = bar
                .child(ui::setting_detail(format!("{count} selected"), palette))
                .child(
                    action("memory-bulk-move", "Move to…", palette)
                        .on_click(cx.listener(|this, _, _, cx| this.start_bulk_transfer(false, cx))),
                )
                .child(
                    action("memory-bulk-copy", "Copy to…", palette)
                        .on_click(cx.listener(|this, _, _, cx| this.start_bulk_transfer(true, cx))),
                )
                .child(
                    action("memory-bulk-forget", "Forget", palette).on_click(cx.listener(|this, _, _, cx| {
                        if !this.busy && !this.selected_notes.is_empty() {
                            this.moving = None;
                            this.editor = None;
                            this.confirming_forget = Some(ForgetConfirmation::Selected);
                            cx.notify();
                        }
                    })),
                )
                .child(
                    action("memory-bulk-clear", "Clear", palette).on_click(cx.listener(|this, _, _, cx| {
                        if !this.busy {
                            this.clear_note_selection();
                            cx.notify();
                        }
                    })),
                );
        }
        v_flex().child(bar).children(self.moving_panel(true, palette, cx)).when(
            self.confirming_forget == Some(ForgetConfirmation::Selected),
            |controls| {
                controls.child(
                    h_flex()
                        .flex_wrap()
                        .gap_2()
                        .child(ui::setting_detail(
                            format!("Forget {count} {}?", notes_word(count)),
                            palette,
                        ))
                        .child(
                            ui::button(
                                "memory-bulk-confirm",
                                format!("Forget {count} {}", notes_word(count)),
                                palette,
                            )
                            .debug_selector(|| "memory-bulk-confirm".into())
                            .on_click(cx.listener(|this, _, _, cx| this.forget_selected_notes(cx))),
                        )
                        .child(action("memory-bulk-cancel", "Cancel", palette).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.confirming_forget = None;
                                cx.notify();
                            },
                        ))),
                )
            },
        )
    }

    pub(super) fn note_checkbox(
        &self,
        id: Uuid,
        preview: &str,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let name = SharedString::from(format!("memory-select-{id}"));
        let checked = self.selected_notes.contains(&id);
        ui::focusable(
            h_flex()
                .id(name.clone())
                .justify_center()
                .flex_none()
                .size(px(28.))
                .cursor_pointer()
                .child(
                    h_flex()
                        .size(px(16.))
                        .rounded(px(4.))
                        .justify_center()
                        .border_1()
                        .border_color(if checked { palette.foreground } else { palette.icon })
                        .when(checked, |square| {
                            square
                                .bg(palette.foreground)
                                .child(ui::icon(IconName::Check, palette.primary_foreground).size(px(12.)))
                        }),
                ),
            palette,
        )
        .role(gpui_kit::accesskit::Role::CheckBox)
        .aria_toggled(if checked {
            gpui_kit::accesskit::Toggled::True
        } else {
            gpui_kit::accesskit::Toggled::False
        })
        .aria_label(format!("Select note: {preview}"))
        .debug_selector(move || name.to_string())
        .on_click(cx.listener(move |this, _, _, cx| this.toggle_note_selection(id, cx)))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
            if event.keystroke.key == "space" {
                this.toggle_note_selection(id, cx);
                cx.stop_propagation();
            }
        }))
    }
}

pub(super) fn note_batch(
    ids: &[Uuid],
    done: &str,
    action: &str,
    destination: &str,
    mut apply: impl FnMut(Uuid) -> std::io::Result<bool>,
) -> std::io::Result<String> {
    let mut succeeded = 0;
    let mut first_error = None;
    for &id in ids {
        match apply(id) {
            Ok(true) => succeeded += 1,
            Ok(false) => {}
            Err(error) if succeeded == 0 => return Err(error),
            Err(error) => {
                first_error = Some(error);
                break;
            }
        }
    }
    let mut message = format!("{done} {succeeded} {}{destination}.", notes_word(succeeded));
    let failed = ids.len() - succeeded;
    if failed > 0 {
        message.push_str(&format!(" {failed} {} could not be {action}", notes_word(failed)));
        if let Some(error) = first_error {
            message.push_str(&format!(": {error}"));
        } else {
            message.push('.');
        }
    }
    Ok(message)
}
