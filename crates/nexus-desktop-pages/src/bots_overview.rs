//! The bot page's Overview (canvas 04): who the bot is, then "When it runs", its triggers. Each trigger is a card
//! (design `pag_ELhe0QRS3f6l`): when it runs, what the bot does, then its repositories, next run or who may wake it,
//! with a switch and a "…" menu whose Delete… asks inside the card. "+ Add" opens the same menu and trigger form as
//! New bot ([`crate::trigger_sheet`]) under the list; a click on a card (or Edit) opens that form in its place, filled
//! from the saved trigger, and Save replaces it.
//! A GitHub row is one trigger per repository: its Save adds, replaces and deletes them in one batch
//! ([`bot_trigger_edit::writes`]). A row that can never run (a webhook, a manual or mention trigger, an old GitHub
//! shape) says why on its meta line, after a red ✕ ([`bot_trigger_edit::never_line`]), and does not open, but for a
//! Slack trigger saved with a channel's name: it opens to pick the channel again. A Slack row names its channel, and a
//! Linear row its team, from what the connectors see, read when the bot has such a trigger. A Linear filter in a shape
//! the form never writes shows its kind and does not open. Under the list, what happens to missed runs. The times come
//! from Gateway's `nextRunAt` when it sends one ([`bot_trigger_rows::when`]).
//!
//! [`bot_trigger_edit::writes`]: nexus_desktop_models::bot_trigger_edit::writes
//! [`bot_trigger_edit::never_line`]: nexus_desktop_models::bot_trigger_edit::never_line
//! [`bot_trigger_rows::when`]: nexus_desktop_models::bot_trigger_rows::when

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bot_triggers::{BotTrigger, TriggerKind};
use nexus_client::bots::Bot;
use nexus_desktop_models::bot_github::{groups, repos_of};
use nexus_desktop_models::bot_slack;
use nexus_desktop_models::bot_trigger_edit::{Known, TriggerWrite, draft_of, never_line, writes};
use nexus_desktop_models::bot_trigger_rows::{MISSED_RUNS, title, when};
use nexus_desktop_models::bots::{Bots, BotsEvent, Load, WriteState};
use nexus_desktop_models::bots_triggers::{AddKind, TriggerDraft};
use nexus_desktop_ui::menu::{MenuTrigger as _, menu_box, menu_item_hover};

use super::BotPage;
use crate::bot_new::select::DIALOG_PRIORITY;
use crate::bot_new::{ProjectChoice, local_timezone};
use crate::palette::Palette;
use crate::tokens;
use crate::trigger_sheet::add_menu::{AddsTriggers, add_button};
use crate::trigger_sheet::repos::RepoOffer;
use crate::trigger_sheet::{TriggerSheet, TriggerSheetEvent};
use crate::{palette, ui};

/// The open trigger form: a new trigger, or the row it changes (by its first trigger's id).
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
    /// The organization's projects, for the GitHub trigger's repositories.
    projects: Vec<ProjectChoice>,
    sheet: Entity<TriggerSheet>,
    form: Option<Form>,
    menu_open: bool,
    /// The row whose "…" menu is open, by its first trigger's id.
    row_menu: Option<String>,
    /// The row whose Delete… was picked: it asks inside the card.
    deleting: Option<String>,
    /// Save was pressed: the form closes once the write lands.
    saving: bool,
    _watch: [Subscription; 2],
}

impl BotSchedules {
    pub fn new(
        bots: Entity<Bots>,
        id: String,
        projects: Vec<ProjectChoice>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let local = local_timezone();
        let sheet = cx.new(|cx| TriggerSheet::new("bot", &local, bots.clone(), window, cx));
        let watch = cx.subscribe(&bots, |this: &mut Self, bots, event: &BotsEvent, cx| match event {
            BotsEvent::Triggers(id) if *id == this.id => {
                let write = bots.read(cx).trigger_write(id).clone();
                if this.saving && write == WriteState::Idle {
                    this.form = None;
                }
                if write != WriteState::Sending {
                    this.saving = false;
                    this.sheet.update(cx, |sheet, cx| sheet.set_busy(false, cx));
                }
                let id = id.clone();
                bots.update(cx, |bots, cx| read_names(bots, &id, cx));
                cx.notify();
            }
            BotsEvent::Connectors | BotsEvent::Reset => cx.notify(),
            _ => {}
        });
        let answers = cx.subscribe(
            &sheet,
            |this: &mut Self, _, event: &TriggerSheetEvent, cx| match event {
                TriggerSheetEvent::Submit(draft) => this.save(draft, cx),
                TriggerSheetEvent::Cancel => {
                    this.form = None;
                    cx.notify();
                }
            },
        );
        bots.update(cx, |bots, cx| {
            bots.load_triggers(&id, cx);
            read_names(bots, &id, cx);
        });
        Self {
            bots,
            id,
            local,
            projects,
            sheet,
            form: None,
            menu_open: false,
            row_menu: None,
            deleting: None,
            saving: false,
            _watch: [watch, answers],
        }
    }

    /// The organization's projects, read again.
    pub fn set_projects(&mut self, projects: Vec<ProjectChoice>, cx: &mut Context<Self>) {
        self.projects = projects;
        cx.notify();
    }

    /// The bot's runs an hour, which caps a schedule.
    fn cap(&self, cx: &App) -> usize {
        self.bots
            .read(cx)
            .bot(&self.id)
            .map_or(nexus_desktop_models::bot_schedule::RUNS_PER_HOUR, |bot| {
                bot.limits.runs_per_hour as usize
            })
    }

    /// The repositories of the projects the bot works in. None known: only "Every repository it works in".
    fn offer(&self, cx: &App) -> RepoOffer {
        let works_in = self
            .bots
            .read(cx)
            .bot(&self.id)
            .map(|bot| bot.projects.clone())
            .unwrap_or_default();
        RepoOffer::new(&self.projects, &works_in, false)
    }

    /// Ready the form for the bot: its cap and its repositories.
    fn ready_sheet(&mut self, cx: &mut Context<Self>) {
        let (cap, offer) = (self.cap(cx), self.offer(cx));
        self.sheet.update(cx, |sheet, cx| {
            sheet.set_cap(cap, cx);
            sheet.set_offer(offer, cx);
        });
        self.menu_open = false;
        self.row_menu = None;
        self.deleting = None;
        cx.notify();
    }

    /// Open the form for one row, filled from its saved triggers.
    fn open(&mut self, group: &[BotTrigger], draft: &TriggerDraft, window: &mut Window, cx: &mut Context<Self>) {
        self.ready_sheet(cx);
        self.sheet.update(cx, |sheet, cx| sheet.fill(draft, true, window, cx));
        self.form = group.first().map(|first| Form::Edit(first.id.clone()));
    }

    /// Save the form: a new trigger's requests, or the writes that make its row what the form says, in one batch.
    fn save(&mut self, draft: &TriggerDraft, cx: &mut Context<Self>) {
        let Some(form) = self.form.clone() else {
            return;
        };
        let (cap, every) = (self.cap(cx), self.offer(cx).every);
        let Ok(requests) = draft.requests_at(&every, cap) else {
            return;
        };
        let batch = match form {
            Form::New => requests.into_iter().map(TriggerWrite::Post).collect(),
            Form::Edit(first) => {
                let bots = self.bots.read(cx);
                let Some(triggers) = bots.triggers(&self.id).ready() else {
                    return;
                };
                let Some(group) = groups(triggers)
                    .into_iter()
                    .map(|row| row.into_iter().map(|at| triggers[at].clone()).collect::<Vec<_>>())
                    .find(|row| row[0].id == first)
                else {
                    return;
                };
                writes(&group, requests)
            }
        };
        self.saving = true;
        self.sheet.update(cx, |sheet, cx| sheet.set_busy(true, cx));
        let id = self.id.clone();
        self.bots.update(cx, |bots, cx| bots.write_triggers(&id, batch, cx));
    }

    /// One trigger's card (design `pag_ELhe0QRS3f6l`, boards T1 and T2): `group` is one trigger, or the GitHub
    /// triggers that differ only in repository ([`nexus_desktop_models::bot_github::groups`]). Its kind's tile, then
    /// when it runs as the title, what the bot does (the prompt), and a meta line: the repositories, the next run, who
    /// may wake it, or why it never runs. Its switch, "…" menu and Delete act on all of the group.
    fn render_row(
        &self,
        at: usize,
        group: Vec<BotTrigger>,
        known: Known,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let trigger = group[0].clone();
        let id = trigger.id.clone();
        let never = never_line(&trigger);
        // A Slack trigger saved with a channel's name opens to pick the channel again; other rows that never run don't.
        let opens = matches!(never, None | Some(bot_slack::NAME_NEVER));
        let draft = opens.then(|| draft_of(&group, known)).flatten();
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
        let more = self.render_more(at, &id, &group, draft.clone(), palette, cx);
        // Off: the words drop to the faint ink, never an opacity, so they keep their contrast.
        let (title_ink, body_ink) = if enabled {
            (palette.strong, palette.text_2())
        } else {
            (palette.text_3(), palette.text_3())
        };
        let head = h_flex()
            .min_h(px(TILE))
            .gap(px(6.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(title_ink)
                    .child(title(&trigger, known)),
            )
            .child(more)
            .child(div().pl(px(4.)).child(switch));
        let prompt = trigger.prompt.trim().to_string();
        let does = (!prompt.is_empty()).then(|| {
            h_flex()
                .debug_selector(move || format!("bot-trigger-does-{at}"))
                .items_start()
                .gap(px(8.))
                .text_size(px(13.))
                .line_height(px(LINE))
                .text_color(body_ink)
                .child(ui::icon(Lucide::CornerDownRight, palette.text_3()).mt(px(2.5)))
                .child(div().flex_1().min_w(px(0.)).line_clamp(PROMPT_LINES).child(prompt))
        });
        let meta = self.render_meta(&group, enabled, never, palette);
        let asked = self.deleting.as_deref() == Some(id.as_str());
        let body = v_flex()
            .flex_1()
            .min_w(px(0.))
            .gap(px(6.))
            .child(head)
            .children(does)
            .children(meta)
            .when(asked, |body| body.child(self.render_confirm(at, &group, palette, cx)));
        let tile = div()
            .flex_none()
            .size(px(TILE))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(tokens::ROW_RADIUS))
            .bg(ui::inset(palette))
            .border_1()
            .border_color(palette.border)
            .child(ui::icon(kind_icon(trigger.kind), body_ink).size(px(16.)));
        let card = h_flex()
            .id(("bot-trigger", at))
            .debug_selector(move || format!("bot-trigger-{at}"))
            .w_full()
            .items_start()
            .gap(px(12.))
            .p(px(14.))
            .rounded(px(CARD_RADIUS))
            .bg(palette.raised)
            .border_1()
            .border_color(palette.border)
            .child(tile)
            .child(body);
        match draft {
            Some(draft) => {
                let lit = lit(palette);
                card.cursor_pointer()
                    .hover(move |style| style.bg(lit))
                    .on_click(cx.listener(move |this, _, window, cx| this.open(&group, &draft, window, cx)))
                    .into_any_element()
            }
            None => card.into_any_element(),
        }
    }

    /// The card's meta line: why it never runs (a red ✕), else Off, else the repositories, the next run and who may
    /// wake it, as many as apply. None when nothing applies.
    fn render_meta(
        &self,
        group: &[BotTrigger],
        enabled: bool,
        never: Option<&'static str>,
        palette: Palette,
    ) -> Option<Div> {
        let line = h_flex()
            .flex_wrap()
            .gap_x(px(16.))
            .gap_y(px(4.))
            .text_size(px(13.))
            .line_height(px(LINE))
            .text_color(palette.text_3());
        if let Some(reason) = never {
            return Some(
                line.text_color(palette.text_2()).child(
                    h_flex()
                        .items_start()
                        .gap(px(6.))
                        .child(ui::icon(Lucide::X, palette.destructive).mt(px(2.5)))
                        .child(div().flex_1().min_w(px(0.)).child(reason)),
                ),
            );
        }
        if !enabled {
            return Some(line.child("Off. Turn it on to run again."));
        }
        let trigger = &group[0];
        let mut parts: Vec<AnyElement> = Vec::new();
        let repos = repos_of(group);
        if !repos.is_empty() {
            let more = repos.len().saturating_sub(REPOS_SHOWN);
            let names = h_flex()
                .flex_wrap()
                .gap_x(px(10.))
                .gap_y(px(4.))
                .child(ui::icon(Lucide::BookMarked, palette.text_3()))
                .children(repos.into_iter().take(REPOS_SHOWN).map(|repo| {
                    div()
                        .font_family(ui::MONO)
                        .text_size(px(12.))
                        .text_color(palette.text_2())
                        .child(repo)
                }))
                .when(more > 0, |names| names.child(format!("+{more} more")));
            parts.push(names.into_any_element());
        }
        let next = when(trigger, &chrono::Local::now(), &self.local);
        if !next.is_empty() {
            parts.push(div().child(next).into_any_element());
        }
        if trigger.kind == TriggerKind::Slack {
            let who = match trigger.allowed_senders.len() {
                0 => "Only you can wake it".to_string(),
                1 => "1 person can wake it".to_string(),
                n => format!("{n} people can wake it"),
            };
            parts.push(div().child(who).into_any_element());
        }
        (!parts.is_empty()).then(|| line.children(parts))
    }

    /// "…": Edit when the card opens, then Delete… under a rule.
    fn render_more(
        &self,
        at: usize,
        id: &str,
        group: &[BotTrigger],
        draft: Option<TriggerDraft>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.row_menu.as_deref() == Some(id);
        let (key, toggle) = (id.to_string(), id.to_string());
        let button = crate::row::icon_button(("bot-trigger-more", at), Lucide::Ellipsis, "More", palette)
            .debug_selector(move || format!("bot-trigger-more-{at}"))
            .menu_trigger(
                open,
                cx,
                move |this: &BotSchedules| this.row_menu.as_deref() == Some(key.as_str()),
                move |this, _, cx| {
                    this.row_menu = (this.row_menu.as_deref() != Some(toggle.as_str())).then(|| toggle.clone());
                    cx.notify();
                },
            );
        let menu = open.then(|| {
            let item = |name: &'static str, icon: Lucide, ink: Hsla| {
                h_flex()
                    .id(SharedString::from(format!("bot-trigger-{name}-{at}")))
                    .debug_selector(move || format!("bot-trigger-{name}-{at}"))
                    .h(px(tokens::ROW_HEIGHT))
                    .px(px(10.))
                    .gap(px(8.))
                    .rounded(px(tokens::ROW_RADIUS))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .text_color(ink)
                    .hover(move |style| menu_item_hover(style, palette))
                    .child(ui::icon(icon, ink))
            };
            let edit = draft.map(|draft| {
                let group = group.to_vec();
                item("edit", Lucide::Pencil, palette.foreground)
                    .child("Edit")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.open(&group, &draft, window, cx);
                    }))
            });
            let delete = item("delete", Lucide::Trash, palette.destructive)
                .child("Delete…")
                .on_click(cx.listener({
                    let id = id.to_string();
                    move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.row_menu = None;
                        this.deleting = Some(id.clone());
                        cx.notify();
                    }
                }));
            let has_edit = edit.is_some();
            let body = menu_box(SharedString::from(format!("bot-trigger-menu-{at}")), 180., palette)
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    if this.row_menu.take().is_some() {
                        cx.notify();
                    }
                }))
                .children(edit)
                .when(has_edit, |body| {
                    body.child(div().my(px(4.)).h(px(1.)).bg(palette.border))
                })
                .child(delete);
            div().absolute().right_0().top(px(ui::CONTROL_HEIGHT)).child(
                deferred(
                    anchored()
                        .anchor(Anchor::TopRight)
                        .offset(point(px(0.), px(4.)))
                        .snap_to_window_with_margin(px(12.))
                        .child(crate::motion::fade_in(
                            body,
                            SharedString::from(format!("bot-trigger-menu-in-{at}")),
                        )),
                )
                .with_priority(DIALOG_PRIORITY),
            )
        });
        div().relative().child(button).children(menu).into_any_element()
    }

    /// Delete…'s question, inside the card under a rule: Cancel, or Delete for every trigger of the row.
    fn render_confirm(&self, at: usize, group: &[BotTrigger], palette: Palette, cx: &mut Context<Self>) -> Div {
        let ids: Vec<String> = group.iter().map(|trigger| trigger.id.clone()).collect();
        let cancel = ui::button(("bot-trigger-cancel", at), "Cancel", palette)
            .debug_selector(move || format!("bot-trigger-cancel-{at}"))
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.deleting = None;
                cx.notify();
            }));
        let delete = ui::danger_button(("bot-trigger-delete", at), "Delete", palette)
            .debug_selector(move || format!("bot-trigger-confirm-delete-{at}"))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.deleting = None;
                let bot = this.id.clone();
                this.bots.update(cx, |bots, cx| bots.delete_triggers(&bot, &ids, cx));
                cx.notify();
            }));
        h_flex()
            .debug_selector(move || format!("bot-trigger-confirm-{at}"))
            .mt(px(4.))
            .pt(px(12.))
            .gap(px(8.))
            .border_t_1()
            .border_color(palette.border)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(13.))
                    .text_color(palette.text_2())
                    .child("Delete this trigger? It no longer wakes the bot."),
            )
            .child(cancel)
            .child(delete)
    }
}

/// The kind's tile and the title's line: one height, so the title centres on the tile.
const TILE: f32 = 32.;
/// The card's corners: a frame, as `pag_ELhe0QRS3f6l` draws it.
const CARD_RADIUS: f32 = 12.;
/// The line height of the card's 13 px lines.
const LINE: f32 = 19.;
/// What the bot does is cut after this many lines; the form shows all of it.
const PROMPT_LINES: usize = 2;
/// Repositories named on the meta line before "+N more".
const REPOS_SHOWN: usize = 3;

/// A card's hover fill: the page's hover tint laid over the card, opaque.
fn lit(palette: Palette) -> Hsla {
    let mut fill = palette.raised.blend(palette.hover);
    fill.a = 1.;
    fill
}

impl AddsTriggers for BotSchedules {
    fn add_prefix(&self) -> &'static str {
        "bot"
    }

    fn add_menu_open(&self) -> bool {
        self.menu_open
    }

    fn set_add_menu(&mut self, open: bool, cx: &mut Context<Self>) {
        self.menu_open = open;
        cx.notify();
    }

    fn add_kind(&mut self, kind: AddKind, window: &mut Window, cx: &mut Context<Self>) {
        self.ready_sheet(cx);
        self.sheet.update(cx, |sheet, cx| sheet.open_new(kind, window, cx));
        self.form = Some(Form::New);
    }
}

/// Read the Slack channels when bot `id` has a Slack trigger, and the Linear teams when it has a Linear one, so its
/// rows name them.
fn read_names(bots: &mut Bots, id: &str, cx: &mut Context<Bots>) {
    let has = |bots: &Bots, kind: TriggerKind| {
        bots.triggers(id)
            .ready()
            .is_some_and(|triggers| triggers.iter().any(|trigger| trigger.kind == kind))
    };
    if has(bots, TriggerKind::Slack) {
        bots.load_slack_channels(cx);
    }
    if has(bots, TriggerKind::Linear) {
        bots.load_linear_teams(cx);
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
        let every = self.offer(cx).every;
        let bots = self.bots.read(cx);
        let list = bots.triggers(&self.id).clone();
        let write = bots.trigger_write(&self.id).clone();
        let channels = bots.slack_channels().ready().cloned().unwrap_or_default();
        let teams = bots.linear_teams().ready().cloned().unwrap_or_default();
        let known = Known {
            every: &every,
            channels: &channels,
            teams: &teams,
        };
        let head = h_flex()
            .child(div().flex_1().child(ui::label("When it runs", palette)))
            .when(self.form.is_none(), |head| head.child(add_button(self, palette, cx)));
        let body: Vec<AnyElement> = match &list {
            Load::Idle | Load::Loading => vec![ui::footnote("Reading its triggers…", palette).into_any_element()],
            Load::Failed(line) => vec![ui::error_line(line.clone(), palette).into_any_element()],
            Load::Ready(triggers) if triggers.is_empty() && self.form.is_none() => {
                vec![ui::footnote("Nothing wakes it yet. Add a trigger, or message it.", palette).into_any_element()]
            }
            Load::Ready(triggers) => {
                let mut rows = Vec::new();
                for (at, group) in groups(triggers).into_iter().enumerate() {
                    let group: Vec<BotTrigger> = group.into_iter().map(|at| triggers[at].clone()).collect();
                    if self.form == Some(Form::Edit(group[0].id.clone())) {
                        rows.push(self.sheet.clone().into_any_element());
                    } else {
                        rows.push(self.render_row(at, group, known, palette, cx));
                    }
                }
                if self.form == Some(Form::New) {
                    rows.push(self.sheet.clone().into_any_element());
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
                let (bots, id, projects) = (self.bots.clone(), self.id.clone(), self.projects.clone());
                let schedules = cx.new(|cx| BotSchedules::new(bots, id, projects, window, cx));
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

#[cfg(test)]
#[path = "bots/overview_tests.rs"]
mod tests;
