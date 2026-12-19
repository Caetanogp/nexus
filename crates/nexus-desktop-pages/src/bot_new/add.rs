//! New bot's "When it runs": the triggers added so far, the Add button with its menu, and the trigger form
//! ([`crate::trigger_sheet`]) open in the list itself, for a kind picked or for a trigger clicked to change it.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_models::bots_triggers::{AddKind, TriggerDraft};

use super::select::field_frame;
use super::{Adding, NewBotForm};
use crate::palette::Palette;
use crate::trigger_sheet::TriggerSheetEvent;
use crate::trigger_sheet::add_menu::{AddsTriggers, add_button, kind_icon};
use crate::ui;

impl AddsTriggers for NewBotForm {
    fn add_prefix(&self) -> &'static str {
        "new-bot"
    }

    fn add_menu_open(&self) -> bool {
        self.adding == Adding::Menu
    }

    /// Opening the menu closes the form and any select.
    fn set_add_menu(&mut self, open: bool, cx: &mut Context<Self>) {
        self.adding = if open { Adding::Menu } else { Adding::None };
        self.editing = None;
        self.open = None;
        cx.notify();
    }

    fn add_kind(&mut self, kind: AddKind, window: &mut Window, cx: &mut Context<Self>) {
        self.sheet.update(cx, |sheet, cx| sheet.open_new(kind, window, cx));
        self.show_sheet(None, cx);
    }
}

impl NewBotForm {
    pub(super) fn render_triggers(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let head = h_flex()
            .child(div().flex_1().child(ui::label("When it runs", palette)))
            .child(add_button(self, palette, cx));
        let mut sheet = (self.adding == Adding::Sheet).then(|| self.sheet.clone().into_any_element());
        let mut rows: Vec<AnyElement> = Vec::new();
        for (at, trigger) in self.triggers.iter().enumerate() {
            if self.editing == Some(at) {
                rows.extend(sheet.take());
                continue;
            }
            let row = field_frame(h_flex(), palette)
                .id(("new-bot-trigger", at))
                .h(px(44.))
                .px(px(10.))
                .gap(px(10.))
                .cursor_pointer()
                .hover(|style| style.bg(palette.hover))
                .child(ui::icon(kind_icon(trigger.kind()), palette.icon))
                .child(
                    ui::two_lines(trigger.title(), trigger.detail(), palette)
                        .flex_1()
                        .min_w(px(0.)),
                )
                .child(
                    div()
                        .id(("new-bot-remove-trigger", at))
                        .cursor_pointer()
                        .child(ui::icon(Lucide::X, palette.faint))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if at < this.triggers.len() {
                                this.triggers.remove(at);
                                this.editing = None;
                            }
                            cx.notify();
                        })),
                )
                .on_click(cx.listener(move |this, _, window, cx| this.edit_trigger(at, window, cx)));
            rows.push(row.into_any_element());
        }
        v_flex()
            .gap(px(6.))
            .child(head)
            .children(rows)
            .children(sheet)
            .child(ui::footnote(
                "You can always message it too. It never runs on its own message.",
                palette,
            ))
    }

    /// Opens the form of trigger `at`, filled, in its row; saving it replaces the trigger.
    fn edit_trigger(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(trigger) = self.triggers.get(at).cloned() {
            self.sheet
                .update(cx, |sheet, cx| sheet.fill(&trigger, true, window, cx));
            self.show_sheet(Some(at), cx);
        }
    }

    fn show_sheet(&mut self, editing: Option<usize>, cx: &mut Context<Self>) {
        self.editing = editing;
        self.open = None;
        self.adding = Adding::Sheet;
        cx.notify();
    }

    /// The form's answer: a trigger to keep (in place of the one it changes), or Cancel.
    pub(super) fn on_sheet(&mut self, event: &TriggerSheetEvent, cx: &mut Context<Self>) {
        if let TriggerSheetEvent::Submit(draft) = event {
            self.keep_trigger(draft.clone());
        }
        self.adding = Adding::None;
        self.editing = None;
        cx.notify();
    }

    fn keep_trigger(&mut self, draft: TriggerDraft) {
        match self.editing.take() {
            Some(at) if at < self.triggers.len() => self.triggers[at] = draft,
            _ => self.triggers.push(draft),
        }
    }
}
