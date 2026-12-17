//! "When it runs": the triggers added so far, the Add button with its menu under it, and the form of the trigger being
//! added, open in the list itself. A click on a trigger opens its form in its row, filled, to change it.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::InputState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_models::bot_schedule::ScheduleDraft;
use nexus_desktop_models::bots_triggers::{AddKind, GithubEvent, TriggerDraft};
use nexus_desktop_ui::menu::{MenuTrigger as _, menu_box, menu_item_hover};

use super::select::{drop_layer, field_frame};
use super::{Adding, NewBotForm};
use crate::palette::Palette;
use crate::{tokens, ui};

/// The icon a kind of trigger shows, in its row and in the Add menu.
pub(super) fn kind_icon(kind: AddKind) -> Lucide {
    match kind {
        AddKind::Schedule => Lucide::Clock,
        AddKind::Github => Lucide::GitPullRequest,
        AddKind::Slack => Lucide::Hash,
        AddKind::Webhook => Lucide::Webhook,
    }
}

impl NewBotForm {
    pub(super) fn render_triggers(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let menu_open = self.adding == Adding::Menu;
        let add = ui::focusable(
            h_flex()
                .id("new-bot-add-trigger")
                .debug_selector(|| "new-bot-add-trigger".into())
                .flex_none()
                .h(px(ui::CONTROL_HEIGHT))
                .px(px(8.))
                .gap(px(4.))
                .rounded(px(tokens::radius::CONTROL))
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.muted)
                .cursor_pointer()
                .hover(|style| style.bg(palette.hover).text_color(palette.strong))
                .child(ui::icon(Lucide::Plus, palette.muted))
                .child("Add"),
            palette,
        )
        .menu_trigger(
            menu_open,
            cx,
            |this: &Self| this.adding == Adding::Menu,
            |this, _, cx| {
                this.adding = if this.adding == Adding::Menu {
                    Adding::None
                } else {
                    Adding::Menu
                };
                this.open = None;
                cx.notify();
            },
        );
        let add = div()
            .relative()
            .child(add)
            .when(menu_open, |anchor| anchor.child(self.render_menu(palette, cx)));
        let head = h_flex()
            .child(div().flex_1().child(ui::label("When it runs", palette)))
            .child(add);
        let mut sheet = match self.adding {
            Adding::Sheet(kind) => Some(self.render_sheet(kind, palette, cx).into_any_element()),
            _ => None,
        };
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

    fn render_menu(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = AddKind::ALL.into_iter().map(|kind| {
            h_flex()
                .id(SharedString::from(format!("new-bot-add-{}", kind.label())))
                .debug_selector(move || format!("new-bot-add-{}", kind.label()))
                .h(px(tokens::ROW_HEIGHT))
                .px(px(10.))
                .gap(px(8.))
                .rounded(px(tokens::ROW_RADIUS))
                .cursor_pointer()
                .hover(|style| menu_item_hover(style, palette))
                .child(ui::icon(kind_icon(kind), palette.icon))
                .child(div().text_size(px(13.5)).child(kind.label()))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(palette.faint)
                        .child(kind.detail()),
                )
                .on_click(cx.listener(move |this, _, window, cx| this.open_sheet(kind, window, cx)))
        });
        let menu = menu_box("new-bot-add-menu", 320., palette)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if this.adding == Adding::Menu {
                    this.adding = Adding::None;
                    cx.notify();
                }
            }))
            .children(rows);
        // Right-aligned under Add, so it opens into the form rather than past its edge.
        div()
            .absolute()
            .bottom_0()
            .right_0()
            .child(drop_layer(crate::motion::fade_in(menu, "new-bot-add-menu-in")))
    }

    fn render_sheet(&self, kind: AddKind, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let fields = &self.sheet;
        let input = |input: &Entity<InputState>| field_frame(ui::input_box(input, palette), palette);
        let body = match kind {
            AddKind::Schedule => v_flex().child(self.schedule.clone()),
            AddKind::Github => v_flex()
                .gap(px(10.))
                .child(ui::field(
                    "Event",
                    h_flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .children(GithubEvent::ALL.into_iter().map(|event| {
                            ui::chip(
                                SharedString::from(format!("new-bot-event-{}", event.label())),
                                event.label(),
                                event == self.event,
                                palette,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.event = event;
                                cx.notify();
                            }))
                        })),
                    palette,
                ))
                .child(ui::field("Branch", input(&fields.branch), palette))
                .child(ui::field("Repositories", input(&fields.repos), palette)),
            AddKind::Slack => v_flex().child(ui::field("Channel", input(&fields.channel), palette)),
            AddKind::Webhook => v_flex().child(ui::footnote(
                "Nexus saves it, but does not give webhook URLs yet. Nothing can call it until it does.",
                palette,
            )),
        };
        let save = if self.editing.is_some() { "Save" } else { "Add trigger" };
        let sheet = v_flex()
            .id("new-bot-sheet")
            .p(px(12.))
            .gap(px(12.))
            .rounded(px(tokens::ROW_RADIUS))
            .border_1()
            .border_color(palette.border)
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(ui::icon(kind_icon(kind), palette.icon))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.strong)
                            .child(kind.label()),
                    ),
            )
            .child(body)
            .child(ui::field("Ask it to", input(&fields.prompt), palette))
            .when_some(self.sheet_error, |sheet, line| {
                sheet.child(ui::error_line(line, palette))
            })
            .child(
                h_flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        ui::button("new-bot-sheet-cancel", "Cancel", palette).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.adding = Adding::None;
                                this.editing = None;
                                this.sheet_error = None;
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        ui::primary_button("new-bot-sheet-add", save, palette)
                            .on_click(cx.listener(move |this, _, _, cx| this.add_trigger(kind, cx))),
                    ),
            );
        crate::motion::fade_in(sheet, "new-bot-sheet-in")
    }

    fn open_sheet(&mut self, kind: AddKind, window: &mut Window, cx: &mut Context<Self>) {
        let blank = match TriggerDraft::empty(kind) {
            TriggerDraft::Schedule { prompt, .. } => TriggerDraft::Schedule {
                schedule: ScheduleDraft::new(&self.setup.timezone),
                prompt,
            },
            blank => blank,
        };
        self.fill_sheet(&blank, None, window, cx);
    }

    /// Opens the form of trigger `at`, filled, in its row; saving it replaces the trigger.
    fn edit_trigger(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(trigger) = self.triggers.get(at).cloned() {
            self.fill_sheet(&trigger, Some(at), window, cx);
        }
    }

    fn fill_sheet(
        &mut self,
        draft: &TriggerDraft,
        editing: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let set = |input: &Entity<InputState>, text: &str, window: &mut Window, cx: &mut Context<Self>| {
            let text = text.to_string();
            input.update(cx, |state, cx| state.set_value(text, window, cx));
        };
        match draft {
            TriggerDraft::Schedule { schedule, .. } => {
                let schedule = schedule.clone();
                self.schedule.update(cx, |editor, cx| editor.set(schedule, window, cx));
            }
            TriggerDraft::Github {
                event, branch, repos, ..
            } => {
                self.event = *event;
                set(&self.sheet.branch, branch, window, cx);
                set(&self.sheet.repos, repos, window, cx);
            }
            TriggerDraft::Slack { channel, .. } => set(&self.sheet.channel, channel, window, cx),
            TriggerDraft::Webhook { .. } => {}
        }
        if !matches!(draft, TriggerDraft::Github { .. }) {
            self.event = GithubEvent::default();
        }
        set(&self.sheet.prompt, draft.prompt(), window, cx);
        self.sheet_error = None;
        self.editing = editing;
        self.open = None;
        self.adding = Adding::Sheet(draft.kind());
        self.sheet.prompt.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    /// The trigger form as a trigger draft.
    fn sheet_draft(&self, kind: AddKind, cx: &App) -> TriggerDraft {
        let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
        let prompt = text(&self.sheet.prompt);
        match kind {
            AddKind::Schedule => TriggerDraft::Schedule {
                schedule: self.schedule.read(cx).draft(cx),
                prompt,
            },
            AddKind::Github => TriggerDraft::Github {
                event: self.event,
                branch: text(&self.sheet.branch),
                repos: text(&self.sheet.repos),
                prompt,
            },
            AddKind::Slack => TriggerDraft::Slack {
                channel: text(&self.sheet.channel),
                prompt,
            },
            AddKind::Webhook => TriggerDraft::Webhook { prompt },
        }
    }

    fn add_trigger(&mut self, kind: AddKind, cx: &mut Context<Self>) {
        let draft = self.sheet_draft(kind, cx);
        match draft.request() {
            Ok(_) => {
                match self.editing.take() {
                    Some(at) if at < self.triggers.len() => self.triggers[at] = draft,
                    _ => self.triggers.push(draft),
                }
                self.adding = Adding::None;
                self.sheet_error = None;
            }
            Err(error) => self.sheet_error = Some(error.line()),
        }
        cx.notify();
    }
}
