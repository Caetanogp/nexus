//! The bot page's Overview (canvas 04): who the bot is, then "When it runs", its triggers. Each trigger has a switch
//! and a Delete that asks once more. A schedule opens in its row to change it, with the same editor as New bot; Add
//! schedule opens an empty one under the list. Under them, what happens to missed runs. The times come from Gateway's
//! `nextRunAt` when it sends one ([`bot_trigger_rows::when`]).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::InputState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bot_triggers::{BotTrigger, BotTriggerRequest, TriggerKind};
use nexus_client::bots::Bot;
use nexus_desktop_models::bot_github::{Upgrade, groups, repos_line, repos_of, upgrade};
use nexus_desktop_models::bot_schedule::ScheduleDraft;
use nexus_desktop_models::bot_trigger_rows::{MISSED_RUNS, title, when};
use nexus_desktop_models::bots::{Bots, BotsEvent, Load, WriteState};
use nexus_desktop_models::bots_triggers::TriggerError;

use super::BotPage;
use crate::bot_new::{field_frame, local_timezone};
use crate::palette::Palette;
use crate::schedule_editor::ScheduleEditor;
use crate::{palette, tokens, ui};

/// The open schedule form: a new schedule, or the trigger it changes.
#[derive(Clone, PartialEq)]
enum Form {
    New,
    Edit(String),
}

/// "When it runs" for one bot.
pub struct BotSchedules {
    bots: Entity<Bots>,
    id: String,
    local: String,
    editor: Entity<ScheduleEditor>,
    prompt: Entity<InputState>,
    form: Option<Form>,
    /// The trigger whose Delete was pressed once.
    deleting: Option<String>,
    /// The form's own check.
    error: Option<String>,
    /// Save was pressed: the form closes once the write lands.
    saving: bool,
    _watch: Subscription,
}

impl BotSchedules {
    pub fn new(bots: Entity<Bots>, id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let local = local_timezone();
        let editor = cx.new(|cx| ScheduleEditor::new(&local, window, cx));
        let prompt = cx.new(|cx| InputState::new(window, cx).placeholder("What it should do then"));
        let watch = cx.subscribe(&bots, |this: &mut Self, bots, event: &BotsEvent, cx| match event {
            BotsEvent::Triggers(id) if *id == this.id => {
                if this.saving && *bots.read(cx).trigger_write(id) == WriteState::Idle {
                    this.form = None;
                }
                if *bots.read(cx).trigger_write(id) != WriteState::Sending {
                    this.saving = false;
                }
                cx.notify();
            }
            BotsEvent::Reset => cx.notify(),
            _ => {}
        });
        bots.update(cx, |bots, cx| bots.load_triggers(&id, cx));
        Self {
            bots,
            id,
            local,
            editor,
            prompt,
            form: None,
            deleting: None,
            error: None,
            saving: false,
            _watch: watch,
        }
    }

    /// Open the form for `trigger`, or for a new schedule.
    fn open(&mut self, trigger: Option<&BotTrigger>, cap: usize, window: &mut Window, cx: &mut Context<Self>) {
        let draft = trigger
            .and_then(|trigger| trigger.schedule.as_ref())
            .map(ScheduleDraft::from_schedule)
            .unwrap_or_else(|| ScheduleDraft::new(&self.local));
        self.editor.update(cx, |editor, cx| {
            editor.set_cap(cap);
            editor.set(draft, window, cx);
        });
        let prompt = trigger.map(|trigger| trigger.prompt.clone()).unwrap_or_default();
        self.prompt.update(cx, |state, cx| state.set_value(prompt, window, cx));
        self.form = Some(match trigger {
            Some(trigger) => Form::Edit(trigger.id.clone()),
            None => Form::New,
        });
        self.error = None;
        self.deleting = None;
        cx.notify();
    }

    /// Save the open form: the schedule and prompt over the trigger's other settings, or a new schedule trigger.
    fn save(&mut self, cap: usize, cx: &mut Context<Self>) {
        let Some(form) = self.form.clone() else {
            return;
        };
        let schedule = match self.editor.read(cx).draft(cx).schedule(cap) {
            Ok(schedule) => schedule,
            Err(_) => {
                self.error = Some(TriggerError::BadSchedule.line().into());
                cx.notify();
                return;
            }
        };
        let prompt = self.prompt.read(cx).value().trim().to_string();
        if prompt.is_empty() {
            self.error = Some(TriggerError::NoPrompt.line().into());
            cx.notify();
            return;
        }
        let (trigger, request) = match &form {
            Form::Edit(trigger) => {
                let bots = self.bots.read(cx);
                let Some(old) = bots
                    .triggers(&self.id)
                    .ready()
                    .and_then(|list| list.iter().find(|old| old.id == *trigger))
                else {
                    return;
                };
                let mut request = old.request();
                request.schedule = Some(schedule);
                request.prompt = prompt;
                (Some(trigger.clone()), request)
            }
            Form::New => (
                None,
                BotTriggerRequest {
                    kind: TriggerKind::Time,
                    prompt,
                    schedule: Some(schedule),
                    ..Default::default()
                },
            ),
        };
        self.error = None;
        self.saving = true;
        let id = self.id.clone();
        self.bots
            .update(cx, |bots, cx| bots.save_trigger(&id, trigger.as_deref(), request, cx));
    }

    fn render_form(&self, cap: usize, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let save = if self.form == Some(Form::New) {
            "Add schedule"
        } else {
            "Save"
        };
        let busy = self.saving;
        v_flex()
            .id("bot-schedule-form")
            .p(px(12.))
            .gap(px(12.))
            .rounded(px(tokens::ROW_RADIUS))
            .border_1()
            .border_color(palette.border)
            .child(self.editor.clone())
            .child(ui::field(
                "Ask it to",
                field_frame(ui::input_box(&self.prompt, palette), palette),
                palette,
            ))
            .children(self.error.clone().map(|line| ui::error_line(line, palette)))
            .child(
                h_flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        ui::button("bot-schedule-cancel", "Cancel", palette).on_click(cx.listener(|this, _, _, cx| {
                            this.form = None;
                            this.error = None;
                            cx.notify();
                        })),
                    )
                    .child(if busy {
                        ui::disabled_button("bot-schedule-save", "Saving…", palette)
                    } else {
                        ui::primary_button("bot-schedule-save", save, palette)
                            .on_click(cx.listener(move |this, _, _, cx| this.save(cap, cx)))
                    }),
            )
            .into_any_element()
    }

    /// One row: `group` is one trigger, or the GitHub triggers that differ only in repository
    /// ([`nexus_desktop_models::bot_github::groups`]). Its switch and Delete act on all of them.
    fn render_row(
        &self,
        at: usize,
        group: Vec<BotTrigger>,
        cap: usize,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let trigger = group[0].clone();
        let id = trigger.id.clone();
        let next = when(&trigger, &chrono::Local::now(), &self.local);
        let repos = repos_line(&repos_of(&group));
        let detail = [next.as_str(), repos.as_str(), trigger.prompt.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let never = match upgrade(&trigger) {
            Some(Upgrade::Never(line)) => Some(line),
            _ => None,
        };
        let enabled = group.iter().all(|trigger| trigger.enabled);
        let switch = ui::switch(("bot-trigger-switch", at), enabled, false, palette).on_click(cx.listener({
            let group = group.clone();
            move |this, _, _, cx| {
                cx.stop_propagation();
                let id = this.id.clone();
                this.bots
                    .update(cx, |bots, cx| bots.set_triggers_enabled(&id, &group, !enabled, cx));
            }
        }));
        let asked = self.deleting.as_deref() == Some(id.as_str());
        let delete = if asked {
            ui::danger_button(("bot-trigger-delete", at), "Delete", palette)
        } else {
            ui::button(("bot-trigger-delete", at), "Delete", palette)
        }
        .on_click(cx.listener({
            let id = id.clone();
            let ids: Vec<String> = group.iter().map(|trigger| trigger.id.clone()).collect();
            move |this, _, _, cx| {
                cx.stop_propagation();
                if this.deleting.as_deref() == Some(id.as_str()) {
                    this.deleting = None;
                    let bot = this.id.clone();
                    this.bots.update(cx, |bots, cx| bots.delete_triggers(&bot, &ids, cx));
                } else {
                    this.deleting = Some(id.clone());
                }
                cx.notify();
            }
        }));
        let row = field_frame(h_flex(), palette)
            .id(("bot-trigger", at))
            .h(px(44.))
            .px(px(10.))
            .gap(px(10.))
            .child(ui::icon(kind_icon(trigger.kind), palette.icon))
            .child(ui::two_lines(title(&trigger), detail, palette).flex_1().min_w(px(0.)))
            .when(asked, |row| {
                row.child(ui::footnote("Press again to delete it.", palette))
            })
            .child(delete)
            .child(switch);
        // Only a schedule opens here; the other kinds change in New bot for now.
        let row = if trigger.kind == TriggerKind::Time {
            row.cursor_pointer()
                .hover(|style| style.bg(palette.hover))
                .on_click(cx.listener(move |this, _, window, cx| this.open(Some(&trigger), cap, window, cx)))
                .into_any_element()
        } else {
            row.into_any_element()
        };
        match never {
            // A trigger saved for an event Gateway never records: say so under it, where Delete is.
            Some(line) => v_flex()
                .gap(px(4.))
                .child(row)
                .child(div().pl(px(10.)).child(ui::error_line(line, palette)))
                .into_any_element(),
            None => row,
        }
    }
}

/// The icon a kind of trigger shows.
fn kind_icon(kind: TriggerKind) -> Lucide {
    match kind {
        TriggerKind::Time => Lucide::Clock,
        TriggerKind::Github => Lucide::GitPullRequest,
        TriggerKind::Slack => Lucide::Hash,
        TriggerKind::Webhook => Lucide::Webhook,
        _ => Lucide::Zap,
    }
}

impl Render for BotSchedules {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(cx);
        let bots = self.bots.read(cx);
        let cap = bots
            .bot(&self.id)
            .map_or(nexus_desktop_models::bot_schedule::RUNS_PER_HOUR, |bot| {
                bot.limits.runs_per_hour as usize
            });
        let list = bots.triggers(&self.id).clone();
        let write = bots.trigger_write(&self.id).clone();
        let add = ui::button("bot-schedule-add", "Add schedule", palette)
            .on_click(cx.listener(move |this, _, window, cx| this.open(None, cap, window, cx)));
        let head = h_flex()
            .child(div().flex_1().child(ui::label("When it runs", palette)))
            .when(self.form.is_none(), |head| head.child(add));
        let body: Vec<AnyElement> = match &list {
            Load::Idle | Load::Loading => vec![ui::footnote("Reading its triggers…", palette).into_any_element()],
            Load::Failed(line) => vec![ui::error_line(line.clone(), palette).into_any_element()],
            Load::Ready(triggers) if triggers.is_empty() && self.form.is_none() => {
                vec![ui::footnote("Nothing wakes it yet. Add a schedule, or message it.", palette).into_any_element()]
            }
            Load::Ready(triggers) => {
                let mut rows = Vec::new();
                for (at, group) in groups(triggers).into_iter().enumerate() {
                    let group: Vec<BotTrigger> = group.into_iter().map(|at| triggers[at].clone()).collect();
                    if self.form == Some(Form::Edit(group[0].id.clone())) {
                        rows.push(self.render_form(cap, palette, cx));
                    } else {
                        rows.push(self.render_row(at, group, cap, palette, cx));
                    }
                }
                if self.form == Some(Form::New) {
                    rows.push(self.render_form(cap, palette, cx));
                }
                rows
            }
        };
        v_flex()
            .w_full()
            .max_w(px(COLUMN))
            .gap(px(6.))
            .child(head)
            .children(body)
            .when_some(
                match write {
                    WriteState::Failed(line) => Some(line),
                    _ => None,
                },
                |card, line| card.child(ui::error_line(line, palette)),
            )
            .child(ui::footnote(MISSED_RUNS, palette))
    }
}

impl BotPage {
    /// The Overview tab: the bot's mark, name and job, then When it runs.
    pub(super) fn render_overview(&mut self, bot: &Bot, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let palette = palette(cx);
        let schedules = match &self.schedules {
            Some(schedules) => schedules.clone(),
            None => {
                let (bots, id) = (self.bots.clone(), self.id.clone());
                let schedules = cx.new(|cx| BotSchedules::new(bots, id, window, cx));
                self.schedules = Some(schedules.clone());
                schedules
            }
        };
        let pays = self.render_pays(bot, palette, cx);
        v_flex()
            .id("bot-overview")
            .size_full()
            .overflow_y_scroll()
            .items_center()
            .px(px(24.))
            .pb(px(32.))
            .gap(px(24.))
            .child(self.render_intro(bot, None, palette, true))
            .children(pays)
            .child(schedules)
            .into_any_element()
    }

    /// Who pays and Account, with the chat's controls (design page "Bots pick a plan the desktop way", board O1): the
    /// gauge's two-option switch, then the bot's login as the strip's gauge, only while the plan pays. A company bot
    /// shows its budget and why. None where the bot runs on the person's own runner.
    fn render_pays(&mut self, bot: &Bot, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        use super::pay_strip::{pay_reasons, pay_segments};
        use super::who_pays::{self, Lock, Payer};
        use nexus_desktop_ui::gauge_popover::{click, pay_switch};

        let facts = self.pay_facts(cx);
        let strip = self.pay_strip(bot, cx)?;
        let field = |key: &'static str, value: AnyElement| {
            h_flex()
                .w_full()
                .items_start()
                .gap(px(12.))
                .child(
                    div()
                        .w(px(KEY_WIDTH))
                        .flex_none()
                        .pt(px(5.))
                        .text_size(px(13.))
                        .text_color(palette.muted)
                        .child(key),
                )
                .child(v_flex().flex_1().min_w_0().gap(px(4.)).child(value))
        };
        let reasons = v_flex()
            .gap(px(2.))
            .children(pay_reasons(bot, &strip, &facts.org, palette));
        let who = if strip.locked == Some(Lock::Company) {
            v_flex()
                .gap(px(4.))
                .child(
                    div()
                        .pt(px(4.))
                        .text_size(px(13.))
                        .child(who_pays::budget_name(&facts.org)),
                )
                .child(reasons)
                .into_any_element()
        } else {
            let saving = matches!(self.bots.read(cx).saving(&self.id), WriteState::Sending);
            let pick = |payer: Payer| {
                (!saving).then(|| click(cx.listener(move |this: &mut BotPage, _, _, cx| this.pick_payer(payer, cx))))
            };
            let options = pay_segments(bot, &strip, &facts.org, "bot-overview-pays", &pick);
            v_flex()
                .gap(px(6.))
                .child(
                    div()
                        .w(px(SWITCH_WIDTH))
                        .child(pay_switch("bot-overview-pay-switch", options, palette)),
                )
                .child(reasons)
                .into_any_element()
        };
        let account = (strip.payer == Payer::Plan && strip.locked.is_none())
            .then(|| self.render_gauge(bot, palette, cx))
            .flatten()
            .map(|gauge| {
                let name = self.bot_login_name(cx);
                h_flex()
                    .debug_selector(|| "bot-overview-account".into())
                    .gap(px(8.))
                    .child(gauge)
                    .children(name.map(|name| div().text_size(px(13.)).child(name)))
                    .into_any_element()
            });
        Some(
            v_flex()
                .debug_selector(|| "bot-overview-pays".into())
                .w_full()
                .max_w(px(COLUMN))
                .gap(px(12.))
                .child(field("Who pays", who))
                .children(account.map(|account| field("Account", account)))
                .into_any_element(),
        )
    }
}

/// The Overview's field names, in one column.
const KEY_WIDTH: f32 = 96.;
/// The Who pays switch, wide enough for "Acme budget" beside "Claude plan".
const SWITCH_WIDTH: f32 = 280.;

/// The Overview's column: Who pays and When it runs.
const COLUMN: f32 = 620.;
