//! Side-chat settings and queue rewrites stay scoped to the side thread. Their menus and queued chips are the session
//! composer's (`code_dock.rs`).
use super::*;
use crate::agents::agent_maker;
use crate::models::effort;
use crate::models::queued_edit::{Before, can_save, changed};
use crate::palette::Palette;
use crate::ui::menu::{menu_box, menu_label, menu_row};
use crate::ui::panel_state::{PanelEvent, row_click};
use crate::ui::queue_drag::{QueuedDrag, drop_before, grip};
use crate::ui::queued_edit::{self as queued_edit_look, RESTING_OPACITY};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use nexus_desktop_composer::marks::maker_mark;
use nexus_workbench::event::{Effort, SessionAgent};
use nexus_workbench::picker_values::Values;

/// The composer menu that is open: the model's, or reasoning and permissions.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Section {
    Model,
    Effort,
}

/// A queued message rewritten in the side chat's composer, as the session's (`queued_edit.rs`): the composer holds the
/// message, and the person's own words and files wait here until the rewrite ends.
pub(super) struct Rewrite {
    pub seq: i64,
    /// The message as the rewrite found it, to tell an unchanged Save.
    pub before: Before,
    /// What the person was writing: it comes back when the rewrite ends.
    pub mine: Mine,
    /// A Save is on its way.
    pub saving: bool,
    /// The side thread's queue holds while the rewrite is open (`queue_hold.rs`). Dropped only once the save
    /// answered, so letting go never races the new text.
    hold: nexus_desktop_sessions::queue_hold::QueueHold,
}

/// The person's draft, set aside while the composer holds a rewrite.
#[derive(Default)]
pub(super) struct Mine {
    pub text: String,
    pub draft: crate::attachments::Draft,
}

impl Rewrite {
    pub(super) fn new(chat: &SideChat, seq: i64, before: Before, mine: Mine) -> Rewrite {
        let hold = nexus_desktop_sessions::queue_hold::QueueHold::new(chat.runs.clone(), chat.summary.id.clone(), seq);
        Rewrite {
            seq,
            before,
            mine,
            saving: false,
            hold,
        }
    }

    /// The save answered: `wb_queue_edit` let the queue go, so closing the rewrite says nothing more.
    pub(super) fn saved(self) -> Mine {
        self.hold.edited();
        self.mine
    }

    /// Cancel: the hold goes, and the queue goes on as it was.
    pub(super) fn cancelled(self) -> Mine {
        self.mine
    }
}

/// The text the composer shows when the message left the queue: the rewrite first, then the person's own words.
fn kept_rewrite(edit: &str, mine: &str) -> String {
    match (edit.trim(), mine.trim()) {
        (_, "") => edit.to_owned(),
        ("", _) => mine.to_owned(),
        _ => format!("{edit}\n\n{mine}"),
    }
}

fn catalog(value: &Value, agent: SessionAgent) -> Vec<Model> {
    let agent = serde_json::to_value(agent).unwrap_or(Value::Null);
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["agent"] == agent)
        .flat_map(|row| row["models"].as_array().into_iter().flatten())
        .filter_map(|row| {
            Some(Model {
                id: row["id"].as_str()?.into(),
                name: row["name"].as_str()?.into(),
                efforts: serde_json::from_value(row["efforts"].clone()).unwrap_or_default(),
                synthetic_default: false,
                resolved_id: row["resolvedId"].as_str().map(String::from),
                fast: row["fast"].as_bool().unwrap_or_default(),
            })
        })
        .collect()
}
impl SideChat {
    /// Open the menu of `section`, or close it when it is open.
    pub(super) fn settings(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        if self.retired || !self.pending.valid() {
            return;
        }
        self.attach_open = false;
        if self.settings == Some(section) {
            self.settings = None;
            cx.notify();
            return;
        }
        self.settings = Some(section);
        if section == Section::Model {
            self.model_event(PanelEvent::Opened, window, cx);
        }
        // Focus stays in the side chat, so Esc closes the menu.
        self.input.focus_handle(cx).focus(window, cx);
        // A coding agent reads its own catalog; Nexus's own agent takes Gateway's models (`gateway_models`).
        if self.summary.agent.coding().is_some() {
            self.load_models(window, cx);
        }
        cx.notify();
    }
    fn load_models(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.models_loading {
            return;
        }
        self.models_loading = true;
        self.catalog_problem = None;
        let read = self.runs.call("wb_agent_models", json!({}));
        cx.spawn_in(window, async move |this, cx| {
            let result = read
                .await
                .unwrap_or_else(|_| Err("The model catalog answer was lost.".into()));
            let _ = this.update(cx, |this, cx| {
                if this.retired || !this.pending.valid() {
                    return;
                }
                this.models_loading = false;
                match result {
                    Ok(value) => this.models = catalog(&value, this.summary.agent),
                    Err(error) => this.catalog_problem = Some(error),
                }
                this.model_list_changed();
                cx.notify();
            });
        })
        .detach();
    }
    pub fn gateway_models(&mut self, models: &[crate::model::ModelChoice]) {
        if self.summary.agent == SessionAgent::Nexus {
            // As the model panel: what can't be picked stays listed, dim, with the reason.
            self.unusable = models
                .iter()
                .filter(|m| !m.usable && m.id != crate::model::AUTO)
                .cloned()
                .collect();
            self.models = models
                .iter()
                .filter(|m| m.usable)
                .map(|m| Model {
                    id: m.id.clone(),
                    name: m.name.clone(),
                    efforts: vec![],
                    synthetic_default: false,
                    resolved_id: None,
                    fast: false,
                })
                .collect();
            self.model_list_changed();
        }
    }
    /// `drag` was dropped on the queued row `target`: the engine moves it there, as in the session (`drop_queued`).
    pub(super) fn drop_queued(&mut self, drag: &QueuedDrag, target: i64, window: &mut Window, cx: &mut Context<Self>) {
        if drag.thread() != self.summary.id {
            return;
        }
        let order: Vec<i64> = self
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Queued { seq, .. } => Some(*seq),
                _ => None,
            })
            .collect();
        let Some(before) = drop_before(&order, drag.seq(), target) else {
            return;
        };
        let args = json!({"threadId":self.summary.id,"seq":drag.seq(),"before":before});
        self.command("wb_queue_move", args, false, None, window, cx);
    }
    /// The pencil on a queued chip: message `seq` (`text`) moves into the composer, its files as the composer's chips.
    /// What the person was writing is set aside, and comes back when the rewrite ends.
    pub(super) fn edit_queued(&mut self, seq: i64, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.retired || !self.pending.valid() || self.rewrite.as_ref().is_some_and(|edit| edit.saving) {
            return;
        }
        // Another chip's rewrite ends first, as its Cancel.
        if self.rewrite.is_some() {
            self.end_rewrite(false, window, cx);
        }
        let mine = Mine {
            text: self.input.read(cx).value().to_string(),
            draft: std::mem::take(&mut self.draft),
        };
        // Its files come back as chips when they are all still on this computer, as the session's.
        let (body, files) = crate::models::attached_files::restorable(&text, std::path::Path::is_file);
        let before = Before {
            text: body.clone(),
            files: files.iter().map(|file| file.name.clone()).collect(),
        };
        self.set_input(body, window, cx);
        if !files.is_empty() {
            self.attach_files(files.iter().map(|file| file.incoming()).collect(), cx);
        }
        self.rewrite = Some(Rewrite::new(self, seq, before, mine));
        self.note = None;
        self.fresh = None;
        self.input.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// The composer's text, as the person would have typed it.
    fn set_input(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.input
            .update(cx, |input, cx| input.set_value(text.clone(), window, cx));
        self.draft_text = text;
        self.draft_revision = self.draft_revision.wrapping_add(1);
    }

    /// Close the rewrite: the composer gives the person's words and files back. `saved`: the save answered.
    pub(super) fn end_rewrite(&mut self, saved: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.rewrite.take() else {
            return;
        };
        let seq = edit.seq;
        let mine = if saved { edit.saved() } else { edit.cancelled() };
        if saved {
            self.fresh = Some(seq);
        }
        self.set_input(mine.text, window, cx);
        self.draft = mine.draft;
        self.input.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// A rewritten message that left the queue another way (sent, taken back): the rewrite stays in the composer as a
    /// new message, in front of the person's own words and files, with a note.
    pub(super) fn preserve_gone_rewrite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        if !self.rewrite.as_ref().is_some_and(|edit| {
            !edit.saving
                && !self
                    .blocks
                    .iter()
                    .any(|b| matches!(b,Block::Queued {seq,..} if *seq==edit.seq))
        }) {
            return;
        }
        let Some(edit) = self.rewrite.take() else {
            return;
        };
        // Nothing waits under that number: no hold to let go.
        let mine = edit.saved();
        let text = kept_rewrite(&self.input.read(cx).value(), &mine.text);
        self.set_input(text, window, cx);
        self.draft.images.extend(mine.draft.images);
        self.draft.files.extend(mine.draft.files);
        self.note = Some(crate::i18n::tr(crate::models::queued_edit::LEFT_QUEUE).into());
        cx.notify();
    }

    /// Enter or Save while a queued message is rewritten in the composer.
    pub(super) fn save_rewrite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_command() {
            return;
        }
        let Some(edit) = &self.rewrite else { return };
        let seq = edit.seq;
        let text = self.input.read(cx).value().trim().to_string();
        if !can_save(&text, self.draft.all().count(), 0, edit.saving) {
            return;
        }
        let files: Vec<String> = self.draft.files.iter().map(|file| file.name.clone()).collect();
        if !changed(&edit.before, &text, &files, self.draft.images.len()) {
            self.end_rewrite(false, window, cx);
            return;
        }
        if let Some(edit) = &mut self.rewrite {
            edit.saving = true;
        }
        let effect = super::operations::Effect::Rewrite {
            seq,
            text: text.clone(),
        };
        let draft = crate::attachments::Draft {
            images: self.draft.images.clone(),
            files: self.draft.files.clone(),
            ..Default::default()
        };
        let (runs, thread, permit) = (self.runs.clone(), self.summary.id.clone(), self.pending.permit());
        self.launch(
            effect,
            async move {
                permit.check()?;
                if draft.is_empty() {
                    return runs
                        .call("wb_queue_edit", json!({"threadId":thread,"seq":seq,"text":text}))
                        .await
                        .unwrap_or_else(|_| {
                            Err("The queue edit answer was lost. Read the queue before retrying.".into())
                        });
                }
                nexus_desktop_composer::message_editor::save_with(runs, thread, seq, text, draft)
                    .await
                    .map(|()| Value::Null)
            },
            cx,
        );
        cx.notify();
    }

    /// The reasoning choices for the model shown in the composer.
    pub(super) fn efforts(&self) -> Vec<(Effort, &'static str)> {
        effort::options(self.summary.agent, &self.models, self.picker_values().model.as_deref())
    }

    pub(super) fn picker_values(&self) -> Values {
        Values::with_pending(
            self.summary.model.as_deref(),
            self.summary.effort,
            self.summary.permission_mode,
            self.summary.pending.as_ref(),
        )
    }

    /// Use `model` (`None`: Default) in the side thread. The menu stays as it is: the model menu's machine says when it
    /// closes (`model_menu.rs`).
    pub(super) fn pick_model(&mut self, model: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.picker_values().effort;
        let next = effort::effort_after_model_change(
            self.summary.agent,
            &self.models,
            model,
            effort::ModelEffort::for_session(self.summary.parent_thread_id.as_deref(), current),
        );
        let mut args = json!({"model":model.unwrap_or_default()});
        if let Some(next) = effort::model_effort_update(
            next,
            effort::EffortState {
                confirmed: self.summary.effort,
                shown: current,
            },
        ) {
            args["effort"] = json!(next.map_or("", Effort::as_str));
        }
        self.thread_update(args, window, cx);
    }

    /// Change the side thread's settings, and close the open menu.
    fn update_thread(&mut self, args: Value, window: &mut Window, cx: &mut Context<Self>) {
        self.settings = None;
        self.thread_update(args, window, cx);
    }

    fn thread_update(&mut self, args: Value, window: &mut Window, cx: &mut Context<Self>) {
        let mut call = json!({"threadId":self.summary.id});
        if let (Some(call), Some(args)) = (call.as_object_mut(), args.as_object()) {
            call.extend(args.clone());
        }
        self.command("wb_thread_update", call, false, None, window, cx);
    }

    /// A menu's box for the side composer: a click outside closes it.
    fn side_menu(&self, id: &'static str, width: f32, p: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        menu_box(id, width, p)
            .text_size(px(13.))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.settings = None;
                cx.notify();
            }))
    }

    /// The model menu, drawn with the model panel's parts (`model_panel_parts`): Default and the agent's models as its
    /// rows, Gateway's models that can't be picked dim with the reason, then Reasoning: Default and the picked model's
    /// own levels. A model is picked from its row: the panel has no field for a model's identifier. A click on a row goes
    /// to the panel's machine (`model_menu.rs`); the pointer only lightens the row under it.
    pub(super) fn render_model_menu(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        use crate::ui::model_panel_parts::{
            RowParts, model_row, reason_line, reasoning_choices, section, segment, track, unavailable_row,
        };
        let values = self.picker_values();
        let selected = values.model.as_deref();
        let agent = self.summary.agent;
        let mark = || Some(maker_mark(agent_maker(agent), 13., p).into_any_element());
        let cursor = self.model_cursor;
        let row = |ix: usize, id: SharedString, name: String, picked: bool| {
            let parts = RowParts {
                name,
                runs_by: None,
                mark: mark(),
                badge: None,
                picked,
                cursor: ix == cursor,
            };
            let selector = id.to_string();
            model_row(id, parts, p)
                .debug_selector(move || selector.clone())
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.model_event(row_click(ix, event), window, cx);
                }))
        };
        // Default is place 0, then the agent's models (`model_menu::places`).
        let rows = std::iter::once(row(
            0,
            "side-model-default".into(),
            "Default".into(),
            selected.is_none(),
        ))
        .chain(self.models.iter().enumerate().map(|(ix, model)| {
            let picked = selected == Some(model.id.as_str());
            row(
                ix + 1,
                format!("side-model-{}", model.id).into(),
                model.name.clone(),
                picked,
            )
        }))
        .collect::<Vec<_>>();
        let efforts = self.efforts();
        let current = values.effort;
        let reasoning = (!efforts.is_empty()).then(|| {
            let buttons = reasoning_choices("side-model-effort", &efforts, Effort::as_str)
                .into_iter()
                .map(|(id, effort, name)| {
                    segment(id, name.into_any_element(), current == effort, p)
                        .flex_none()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.update_thread(json!({"effort": effort.map_or("", Effort::as_str)}), window, cx)
                        }))
                })
                .collect::<Vec<_>>();
            v_flex()
                .px(px(8.))
                .pt(px(8.))
                .pb(px(4.))
                .gap(px(6.))
                .child(section("Reasoning", p))
                .child(track(p).flex_wrap().children(buttons))
        });
        self.side_menu("side-model-menu", 280., p, cx)
            .child(menu_label("Model", p))
            .children(rows)
            .children(self.unusable.iter().map(|model| {
                let reason = reason_line(model.unusable_reason(), p);
                unavailable_row(
                    SharedString::from(format!("side-model-unusable-{}", model.id)),
                    mark(),
                    model.name.clone(),
                    reason,
                    p,
                )
            }))
            .when(self.models_loading, |menu| {
                menu.child(
                    div()
                        .px(px(10.))
                        .py(px(6.))
                        .text_color(p.muted)
                        .child("Loading models…"),
                )
            })
            .when_some(self.catalog_problem.clone(), |menu, error| {
                menu.child(div().px(px(10.)).py(px(6.)).text_color(p.destructive).child(error))
            })
            .when(self.summary.agent.coding().is_some(), |menu| {
                menu.child(
                    menu_row("retry-side-models", "Refresh models".into(), None, false, p)
                        .on_click(cx.listener(|this, _, window, cx| this.load_models(window, cx))),
                )
            })
            .children(reasoning)
            .into_any_element()
    }

    /// Reasoning, as the session's effort menu, and the side chat's one permission mode.
    pub(super) fn render_effort_menu(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let efforts = self.efforts();
        let current = self.picker_values().effort;
        let mut menu = self.side_menu("side-effort-menu", 300., p, cx);
        if !efforts.is_empty() {
            menu = menu
                .child(menu_label("Reasoning", p))
                .child(
                    menu_row("side-effort-default", "Default".into(), None, current.is_none(), p).on_click(
                        cx.listener(|this, _, window, cx| this.update_thread(json!({"effort":""}), window, cx)),
                    ),
                )
                .children(efforts.into_iter().map(|(effort, label)| {
                    menu_row(
                        SharedString::from(format!("side-effort-{}", effort.as_str())),
                        label.into(),
                        None,
                        current == Some(effort),
                        p,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.update_thread(json!({"effort":effort.as_str()}), window, cx)
                    }))
                }))
                .child(div().h(px(8.)));
        }
        // A side chat only reads: its mode is Plan only and can't change (`nexus_workbench::side_chat::MODE`).
        let (label, _) = crate::agents::modes::permission_copy(self.summary.agent, nexus_workbench::side_chat::MODE);
        let hint = "A side chat only reads.";
        menu.child(menu_label("Permissions", p))
            .child(crate::ui::menu::menu_row_still(
                "side-mode",
                label.into(),
                Some(hint.into()),
                true,
                p,
            ))
            .into_any_element()
    }

    /// The pointer came onto queued message `seq`'s chip, or left it: the chip under it opens. A drag opens none.
    fn queued_hovered(&mut self, seq: i64, hovered: bool, cx: &mut Context<Self>) {
        let next = if hovered && !cx.has_active_drag() {
            Some(seq)
        } else if self.hovered_queued == Some(seq) {
            None
        } else {
            return;
        };
        if self.hovered_queued != next {
            self.hovered_queued = next;
            cx.notify();
        }
    }

    /// The queued messages over the composer, as the session's Queued chips: Send now, rewrite, or take back.
    pub(super) fn render_queued(&self, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let queued: Vec<(i64, &str)> = self
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Queued { seq, text } => Some((*seq, text.as_str())),
                _ => None,
            })
            .collect();
        if queued.is_empty() {
            return None;
        }
        let rewriting = self.rewrite.as_ref().map(|edit| edit.seq);
        let classic = !crate::paths::minimal_composer();
        let dragging = cx.has_active_drag();
        let rows = queued.iter().enumerate().map(|(ix, &(seq, text))| {
            // The message rewritten in the composer keeps its place and says so; its ✕ cancels the rewrite.
            if rewriting == Some(seq) {
                return queued_edit_look::editing_row(("side-queued", ix), classic, p)
                    .child(
                        crate::ui::buttons::small_icon_button(("side-queued-cancel", ix), Lucide::X, p)
                            .aria_label(crate::i18n::tr("Cancel the edit"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.rewrite.as_ref().is_some_and(|edit| !edit.saving) {
                                    this.end_rewrite(false, window, cx);
                                }
                            })),
                    )
                    .into_any_element();
            }
            // While another message is rewritten, the rest of the queue rests: readable, and still.
            if rewriting.is_some() {
                let resting = crate::ui::dock_pieces::queued_chip_led(("side-queued", ix), ix, text, None, false, p)
                    .cursor_default();
                return crate::motion::fade_to(resting, ("side-queued-resting", ix), RESTING_OPACITY)
                    .into_any_element();
            }
            let fresh = self.fresh == Some(seq);
            let edit = text.to_string();
            // As the session's queue: with two or more, a row's grip drags it onto another row (`queue_drag.rs`).
            let grip = (queued.len() > 1 && !self.sending).then(|| {
                let drag = QueuedDrag::new(
                    self.summary.id.clone(),
                    seq,
                    crate::ui::dock_pieces::queue_line(text).into(),
                    p,
                );
                grip(("side-queued-grip", ix), drag, p)
                    .debug_selector(move || format!("side-grip-{seq}"))
                    .aria_label("Drag to reorder")
                    .into_any_element()
            });
            let target = p.hover;
            // Under the pointer the chip opens to its whole message, as the session's queue rows do. None opens
            // while a row is dragged; a rewrite rests the queue above.
            let open = !dragging
                && !self.sending
                && self.hovered_queued == Some(seq)
                && crate::ui::dock_pieces::queue_opens(text);
            let chip = crate::ui::dock_pieces::queued_chip_led(("side-queued", ix), ix, text, grip, open, p)
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| this.queued_hovered(seq, *hovered, cx)))
                .when(self.sending, |chip| chip.opacity(0.5))
                // The row a drop would land on lights up; the dragged row itself does not.
                .drag_over::<QueuedDrag>(
                    move |style, drag, _, _| {
                        if drag.seq() == seq { style } else { style.bg(target) }
                    },
                )
                .on_drop(
                    cx.listener(move |this, drag: &QueuedDrag, window, cx| this.drop_queued(drag, seq, window, cx)),
                )
                // The actions keep the chip's first line however far its words open.
                .child(
                    crate::ui::dock_pieces::queue_actions(crate::ui::dock_pieces::QUEUED_CHIP_LINE)
                        .child(
                            crate::ui::card_buttons::text_button(
                                SharedString::from(format!("side-steer-{seq}")),
                                "Send now",
                                false,
                                p,
                            )
                            .debug_selector(move || format!("side-steer-{seq}"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.command(
                                    "wb_queue_steer",
                                    json!({"threadId":this.summary.id,"seq":seq}),
                                    false,
                                    None,
                                    window,
                                    cx,
                                )
                            })),
                        )
                        .child(
                            crate::ui::buttons::small_icon_button(
                                SharedString::from(format!("side-edit-{seq}")),
                                Lucide::Pencil,
                                p,
                            )
                            .on_click(
                                cx.listener(move |this, _, window, cx| this.edit_queued(seq, edit.clone(), window, cx)),
                            ),
                        )
                        .child(
                            crate::ui::buttons::small_icon_button(
                                SharedString::from(format!("side-cancel-{seq}")),
                                Lucide::X,
                                p,
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.command(
                                    "wb_queue_cancel",
                                    json!({"threadId":this.summary.id,"seq":seq}),
                                    false,
                                    None,
                                    window,
                                    cx,
                                );
                                this.input.focus_handle(cx).focus(window, cx);
                            })),
                        ),
                );
            // A message just saved fades its new words in.
            if fresh {
                return crate::motion::fade_in(chip, ("side-queued-fresh", seq as usize)).into_any_element();
            }
            chip.into_any_element()
        });
        Some(
            v_flex()
                .w_full()
                .gap(px(4.))
                .child(crate::ui::dock_pieces::queued_header(
                    queued.len(),
                    "sent in order when this turn ends",
                    p,
                ))
                .children(rows)
                .when(rewriting.is_some(), |rows| rows.child(queued_edit_look::hold_note(p)))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{catalog, kept_rewrite};
    use nexus_workbench::event::{Effort, SessionAgent};
    use serde_json::json;

    #[test]
    fn a_message_gone_from_the_queue_keeps_the_rewrite_in_front_of_the_draft() {
        assert_eq!(kept_rewrite("rewritten", "mine"), "rewritten\n\nmine");
        assert_eq!(kept_rewrite("rewritten", ""), "rewritten");
        assert_eq!(kept_rewrite("  ", "mine"), "mine");
        assert_eq!(kept_rewrite("", ""), "");
    }
    #[test]
    fn catalog_stays_with_its_agent_and_keeps_reported_efforts() {
        let rows = catalog(
            &json!([{"agent":"claude","models":[{"id":"c","name":"Claude","efforts":["high"]}]},{"agent":"codex","models":[{"id":"g","name":"Codex","efforts":["ultra"]}]}]),
            SessionAgent::Codex,
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "g");
        assert_eq!(rows[0].efforts, vec![Effort::Ultra]);
        assert!(catalog(&json!({}), SessionAgent::Claude).is_empty());
    }
}
