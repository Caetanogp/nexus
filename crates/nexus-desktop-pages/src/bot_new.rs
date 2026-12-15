//! The New bot dialog (canvas 02 "Make a bot": the form, adding a trigger, when the form says no). One short form:
//! name and look, the job, when it runs, the coding agent and its model, where it works, the owner and who can see
//! it. Limits and the rest change later in the bot's Overview. Create sends through the window's [`Bots`] model; the
//! triggers are saved once the bot is made, and the dialog then hands the new bot's id to the window to open.
//!
//! The parts live beside it: [`choices`] (what the form offers and says), [`select`] (its selects) and [`add`] (When
//! it runs, with its Add menu and the trigger form that opens in the list).

mod add;
mod choices;
mod select;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bots::{BotAudience, BotOwnerKind};
use nexus_desktop_models::bots::{Bots, BotsEvent, WriteState};
use nexus_desktop_models::bots_rows::NewBot;
use nexus_desktop_models::bots_triggers::{AddKind, Every, GithubEvent, TriggerDraft};
use nexus_desktop_services::model::ModelChoice;
use nexus_desktop_ui::facet::{Look, facet};
use nexus_desktop_ui::glass::FloatingGround;

use self::choices::{keep_model, limits_line, model_label, model_options, name_taken, owner_help, works_in_label};
use self::select::{Choice, Select, field_frame};
use super::{palette, ui};
use crate::palette::Palette;

/// The coding agents a bot's sessions can run, as Gateway names them.
pub const AGENTS: [(&str, &str); 2] = [("claude", "Claude Code"), ("codex", "Codex")];

const WIDTH: f32 = 620.;

/// The line under Name when a bot the person sees has that name already.
const NAME_TAKEN: &str = "You have a bot with this name. Pick another.";

/// This computer's time zone, as an IANA name; UTC when it can't be read.
pub fn local_timezone() -> String {
    iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".into())
}

/// What the dialog asks of its window.
#[derive(Debug, Clone, PartialEq)]
pub enum NewBotEvent {
    /// Cancel, the ✕, Esc, or a click outside.
    Close,
    /// The bot was made: open it.
    Made(String),
}

impl EventEmitter<NewBotEvent> for NewBotForm {}

/// A project the bot can work in: Gateway's id and its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectChoice {
    pub id: String,
    pub name: String,
}

/// What the dialog needs from its window when it opens.
pub struct NewBotSetup {
    pub org_name: SharedString,
    /// Only admins make company bots.
    pub admin: bool,
    pub projects: Vec<ProjectChoice>,
    /// This computer's time zone (IANA), for schedules.
    pub timezone: String,
    /// The catalog's chat models (`/v1/models`), for the Model select.
    pub models: Vec<ModelChoice>,
    /// The person's first name, for the line that says how the bot signs its work.
    pub first_name: Option<String>,
}

/// The Add menu, then the form of the kind picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Adding {
    None,
    Menu,
    Sheet(AddKind),
}

/// The trigger form's text fields, made once and cleared for each new trigger.
struct SheetFields {
    at: Entity<InputState>,
    branch: Entity<InputState>,
    repos: Entity<InputState>,
    channel: Entity<InputState>,
    prompt: Entity<InputState>,
}

pub struct NewBotForm {
    bots: Entity<Bots>,
    setup: NewBotSetup,
    name: Entity<InputState>,
    job: Entity<TextareaState>,
    look: Look,
    agent: &'static str,
    /// `None` is Auto: the agent's own default.
    model: Option<String>,
    projects: Vec<String>,
    company: bool,
    private: bool,
    triggers: Vec<TriggerDraft>,
    adding: Adding,
    /// The select whose menu is open.
    open: Option<Select>,
    every: Every,
    event: GithubEvent,
    sheet: SheetFields,
    sheet_error: Option<&'static str>,
    /// The form's own check, under the field it names.
    error: Option<&'static str>,
    /// Create was pressed and the model is sending.
    sent: bool,
    _watch: Subscription,
    _typing: Vec<Subscription>,
}

impl NewBotForm {
    pub fn new(bots: Entity<Bots>, setup: NewBotSetup, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let taken: Vec<Look> = bots
            .read(cx)
            .sidebar()
            .bots
            .iter()
            .map(|bot| Look::of(bot.avatar.as_deref(), &bot.id))
            .collect();
        let input = |hint: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(hint))
        };
        let name = input("Name it", window, cx);
        let job = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("What should it do, and when should it tell you?")
                .rows(4)
        });
        let sheet = SheetFields {
            at: input("09:00", window, cx),
            branch: input("Any branch", window, cx),
            repos: input("Every repository it works in", window, cx),
            channel: input("#channel", window, cx),
            prompt: input("What it should do then", window, cx),
        };
        let watch = cx.subscribe(&bots, |this: &mut Self, _, event: &BotsEvent, cx| match event {
            BotsEvent::Created(id) if this.sent => {
                this.sent = false;
                cx.emit(NewBotEvent::Made(id.clone()));
            }
            _ => cx.notify(),
        });
        let typing = vec![
            cx.subscribe(&name, |this: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.error = None;
                    cx.notify();
                }
            }),
            cx.subscribe(&job, |this: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && this.error.is_some() {
                    this.error = None;
                    cx.notify();
                }
            }),
        ];
        let projects = setup
            .projects
            .first()
            .map(|project| vec![project.id.clone()])
            .unwrap_or_default();
        Self {
            bots,
            setup,
            name,
            job,
            look: Look::next_unused(&taken),
            agent: AGENTS[0].0,
            model: None,
            projects,
            company: false,
            private: false,
            triggers: Vec::new(),
            adding: Adding::None,
            open: None,
            every: Every::default(),
            event: GithubEvent::default(),
            sheet,
            sheet_error: None,
            error: None,
            sent: false,
            _watch: watch,
            _typing: typing,
        }
    }

    /// Fill the name and the job, as a bot Nexus proposed in a chat opens the form ("Edit first").
    pub fn prefill(&mut self, name: &str, job: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (name, job) = (name.to_string(), job.to_string());
        self.name.update(cx, |state, cx| state.set_value(name, window, cx));
        self.job.update(cx, |state, cx| state.set_value(job, window, cx));
        cx.notify();
    }

    /// Whether the person may pick the company as the owner.
    pub fn company_allowed(&self) -> bool {
        self.setup.admin
    }

    /// The form's own refusal, if Create found a field to fix.
    pub fn error(&self) -> Option<&'static str> {
        self.error
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.name.update(cx, |state, cx| state.focus(window, cx));
    }

    /// Escape's first step: closes an open menu or the trigger form. `false` when none is open, so the window closes
    /// the dialog itself (`Workspace::new_bot_key`).
    pub fn close_panel(&mut self, cx: &mut Context<Self>) -> bool {
        if self.open.take().is_some() {
            cx.notify();
            return true;
        }
        if self.adding == Adding::None {
            return false;
        }
        self.adding = Adding::None;
        cx.notify();
        true
    }

    /// Whether a menu or the trigger form is open.
    pub fn panel_open(&self) -> bool {
        self.adding != Adding::None || self.open.is_some()
    }

    /// Opens the Add menu, as its button does.
    pub fn open_add_menu(&mut self, cx: &mut Context<Self>) {
        self.adding = Adding::Menu;
        self.open = None;
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if !self.busy(cx) {
            cx.emit(NewBotEvent::Close);
        }
    }

    /// Create was pressed and the bot is being made: the dialog stays until Gateway answers.
    pub fn busy(&self, cx: &App) -> bool {
        self.sent && *self.bots.read(cx).creating() == WriteState::Sending
    }

    /// What the form would send.
    pub fn draft(&self, cx: &App) -> NewBot {
        NewBot {
            name: self.name.read(cx).value().to_string(),
            job: self.job.read(cx).value().to_string(),
            owner_kind: if self.company {
                BotOwnerKind::Company
            } else {
                BotOwnerKind::Person
            },
            agent: self.agent.into(),
            model: self.model.clone(),
            projects: self.projects.clone(),
            avatar: Some(self.look.key().into()),
            audience: Some(if self.private {
                BotAudience::Private
            } else {
                BotAudience::Projects
            }),
            triggers: self
                .triggers
                .iter()
                .filter_map(|trigger| trigger.request(&self.setup.timezone).ok())
                .collect(),
            ..Default::default()
        }
    }

    /// Create bot: a name the person sees already is refused here; the model checks the rest and sends. A field to
    /// fix shows under it.
    pub fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy(cx) {
            return;
        }
        let draft = self.draft(cx);
        let taken = {
            let bots = self.bots.read(cx);
            name_taken(&draft.name, bots.sidebar().bots.iter().map(|bot| bot.name.as_str()))
        };
        if taken {
            self.error = Some(NAME_TAKEN);
            cx.notify();
            return;
        }
        match self.bots.update(cx, |bots, cx| bots.create(&draft, cx)) {
            Ok(()) => {
                self.error = None;
                self.sent = true;
            }
            Err(error) => self.error = Some(error.line()),
        }
        cx.notify();
    }

    fn open_sheet(&mut self, kind: AddKind, window: &mut Window, cx: &mut Context<Self>) {
        let blank = TriggerDraft::empty(kind);
        let fields = &self.sheet;
        let set = |input: &Entity<InputState>, text: &str, window: &mut Window, cx: &mut Context<Self>| {
            let text = text.to_string();
            input.update(cx, |state, cx| state.set_value(text, window, cx));
        };
        match &blank {
            TriggerDraft::Schedule { at, .. } => set(&fields.at, at, window, cx),
            TriggerDraft::Github { branch, repos, .. } => {
                set(&fields.branch, branch, window, cx);
                set(&fields.repos, repos, window, cx);
            }
            TriggerDraft::Slack { channel, .. } => set(&fields.channel, channel, window, cx),
            TriggerDraft::Webhook { .. } => {}
        }
        set(&fields.prompt, "", window, cx);
        self.every = Every::default();
        self.event = GithubEvent::default();
        self.sheet_error = None;
        self.adding = Adding::Sheet(kind);
        self.sheet.prompt.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    /// The trigger form as a trigger draft.
    fn sheet_draft(&self, kind: AddKind, cx: &App) -> TriggerDraft {
        let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
        let prompt = text(&self.sheet.prompt);
        match kind {
            AddKind::Schedule => TriggerDraft::Schedule {
                every: self.every,
                at: text(&self.sheet.at),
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
        match draft.request(&self.setup.timezone) {
            Ok(_) => {
                self.triggers.push(draft);
                self.adding = Adding::None;
                self.sheet_error = None;
            }
            Err(error) => self.sheet_error = Some(error.line()),
        }
        cx.notify();
    }

    fn toggle_project(&mut self, id: &str) {
        if let Some(at) = self.projects.iter().position(|picked| picked == id) {
            self.projects.remove(at);
        } else {
            self.projects.push(id.to_string());
        }
    }

    fn render_looks(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        h_flex().gap(px(6.)).children(Look::ALL.into_iter().map(|look| {
            let picked = look == self.look;
            div()
                .id(SharedString::from(format!("new-bot-look-{}", look.key())))
                .size(px(crate::tokens::ROW_HEIGHT))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(crate::tokens::ROW_RADIUS))
                .cursor_pointer()
                .border_color(if picked { palette.strong } else { palette.border })
                .when(picked, |tile| tile.border_2())
                .when(!picked, |tile| tile.border_1().hover(|style| style.bg(palette.hover)))
                .child(facet(
                    SharedString::from(format!("new-bot-look-mark-{}", look.key())),
                    look,
                    24.,
                    palette.foreground,
                    false,
                ))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.look = look;
                    cx.notify();
                }))
        }))
    }

    fn render_agent_and_model(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let agent_label = AGENTS
            .iter()
            .find(|(key, _)| *key == self.agent)
            .map_or(self.agent, |(_, label)| *label);
        let agents = AGENTS
            .into_iter()
            .map(|(key, label)| Choice {
                label: label.into(),
                hint: None,
                picked: key == self.agent,
                pick: Box::new(move |this: &mut Self, _| {
                    this.agent = key;
                    let options = model_options(key, &this.setup.models);
                    this.model = keep_model(this.model.take(), &options);
                }),
            })
            .collect();
        let options = model_options(self.agent, &self.setup.models);
        let model = model_label(self.model.as_deref(), &options);
        let models = options
            .into_iter()
            .map(|option| Choice {
                label: option.label.into(),
                hint: option.id.is_none().then(|| "The agent's own default".into()),
                picked: option.id == self.model,
                pick: Box::new(move |this: &mut Self, _| this.model = option.id.clone()),
            })
            .collect();
        h_flex()
            .items_start()
            .gap(px(14.))
            .child(
                v_flex()
                    .flex_1()
                    .gap(px(4.))
                    .child(ui::label("Coding agent", palette))
                    .child(self.render_select(Select::Agent, agent_label, agents, false, palette, cx)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .gap(px(4.))
                    .child(ui::label("Model", palette))
                    .child(self.render_select(Select::Model, model, models, false, palette, cx)),
            )
    }

    fn render_works_in(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let choices = self
            .setup
            .projects
            .iter()
            .map(|project| {
                let id = project.id.clone();
                Choice {
                    label: project.name.clone().into(),
                    hint: None,
                    picked: self.projects.contains(&project.id),
                    pick: Box::new(move |this: &mut Self, _| this.toggle_project(&id)),
                }
            })
            .collect();
        let label = works_in_label(&self.projects, &self.setup.projects);
        ui::field(
            "Works in",
            self.render_select(Select::WorksIn, label, choices, true, palette, cx),
            palette,
        )
    }

    fn render_owner(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let org = self.setup.org_name.clone();
        let you =
            ui::tab("new-bot-owner-you", "You", !self.company, palette).on_click(cx.listener(|this, _, _, cx| {
                this.company = false;
                cx.notify();
            }));
        let company = ui::tab("new-bot-owner-org", org.clone(), self.company, palette);
        let company = if self.setup.admin {
            company.on_click(cx.listener(|this, _, _, cx| {
                this.company = true;
                cx.notify();
            }))
        } else {
            company.opacity(nexus_desktop_ui::menu::UNAVAILABLE).cursor_default()
        };
        let name = self.name.read(cx).value().to_string();
        let help = owner_help(
            &org,
            self.setup.admin,
            self.company,
            &name,
            self.setup.first_name.as_deref(),
        );
        let audience = |label: &'static str, private: bool| Choice {
            label: label.into(),
            hint: None,
            picked: self.private == private,
            pick: Box::new(move |this: &mut Self, _| this.private = private),
        };
        let seen_by = if self.private { "Only me" } else { "Project members" };
        h_flex()
            .items_start()
            .gap(px(14.))
            .child(
                v_flex()
                    .flex_1()
                    .gap(px(4.))
                    .child(ui::label("Owner", palette))
                    .child(h_flex().child(ui::tabs(palette).child(you).child(company)))
                    .child(ui::footnote(help, palette)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .gap(px(4.))
                    .child(ui::label("Who can see it", palette))
                    .child(self.render_select(
                        Select::Audience,
                        seen_by,
                        vec![audience("Project members", false), audience("Only me", true)],
                        false,
                        palette,
                        cx,
                    )),
            )
    }

    fn render_form(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let error_under = |field: &'static str| {
            self.error
                .filter(|line| field_of(line) == field)
                .map(|line| ui::error_line(line, palette))
        };
        v_flex()
            .gap(px(16.))
            .child(
                h_flex()
                    .items_start()
                    .gap(px(14.))
                    .child(
                        v_flex()
                            .flex_1()
                            .gap(px(4.))
                            .child(ui::label("Name", palette))
                            .child(field_frame(ui::input_box(&self.name, palette), palette))
                            .children(error_under("name")),
                    )
                    .child(ui::field("Look", self.render_looks(palette, cx), palette)),
            )
            .child(
                v_flex()
                    .gap(px(4.))
                    .child(ui::label("Job", palette))
                    .child(
                        div()
                            .p(px(8.))
                            .rounded(px(crate::tokens::ROW_RADIUS))
                            .border_1()
                            .border_color(palette.border)
                            .bg(palette.hover)
                            .text_size(px(13.))
                            .child(Textarea::new(&self.job).appearance(false)),
                    )
                    .child(ui::footnote(
                        "Write it like a note to a new teammate. The bot reads this before every run.",
                        palette,
                    ))
                    .children(error_under("job")),
            )
            .child(self.render_triggers(palette, cx))
            .child(self.render_agent_and_model(palette, cx))
            .children(error_under("agent"))
            .when(!self.setup.projects.is_empty(), |form| {
                form.child(self.render_works_in(palette, cx))
            })
            .child(self.render_owner(palette, cx))
            .children(error_under("owner"))
    }
}

/// Which field a form error sits under.
fn field_of(line: &str) -> &'static str {
    use nexus_desktop_models::bots_rows::NewBotError;
    match line {
        line if line == NewBotError::NoName.line() || line == NAME_TAKEN => "name",
        line if line == NewBotError::NoJob.line() => "job",
        line if line == NewBotError::NoAgent.line() => "agent",
        _ => "owner",
    }
}

impl Render for NewBotForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(cx);
        let creating = self.bots.read(cx).creating().clone();
        let busy = self.sent && creating == WriteState::Sending;
        // A failure from Gateway (a taken name, an outage) sits over the footer.
        let failed = match &creating {
            WriteState::Failed(line) if self.error.is_none() && field_of(line) == "owner" => Some(line.clone()),
            _ => None,
        };
        let head = h_flex()
            .items_start()
            .px(px(18.))
            .pt(px(16.))
            .pb(px(12.))
            .child(
                v_flex()
                    .flex_1()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.strong)
                            .child("New bot"),
                    )
                    .child(ui::footnote(
                        "A bot has one job and runs it on its own. It keeps one chat with you and remembers what it learns.",
                        palette,
                    )),
            )
            .child(
                div()
                    .id("new-bot-close")
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(crate::tokens::radius::CONTROL))
                    .cursor_pointer()
                    .hover(|style| style.bg(palette.hover))
                    .child(ui::icon(Lucide::X, palette.icon))
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            );
        let create = if busy {
            ui::disabled_button("new-bot-create", "Creating…", palette)
        } else {
            ui::primary_button("new-bot-create", "Create bot", palette)
                .on_click(cx.listener(|this, _, _, cx| this.submit(cx)))
        };
        let foot = h_flex()
            .gap(px(8.))
            .px(px(18.))
            .py(px(12.))
            .border_t_1()
            .border_color(palette.border)
            .child(div().flex_1().min_w(px(0.)).child(ui::footnote(limits_line(), palette)))
            .child(
                ui::button("new-bot-cancel", "Cancel", palette).on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            )
            .child(create);
        let dialog = v_flex()
            .id("new-bot-dialog")
            .debug_selector(|| "new-bot-dialog".into())
            .occlude()
            .relative()
            .w(px(WIDTH))
            .max_h_full()
            .rounded(px(14.))
            .floating_ground(14., palette.pop, false, &palette)
            .shadow(palette.pop_shadow(palette.border))
            .text_color(palette.foreground)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(head)
            .child(
                div()
                    .id("new-bot-body")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .px(px(18.))
                    .pt(px(4.))
                    .pb(px(16.))
                    .child(self.render_form(palette, cx)),
            )
            .when_some(failed, |dialog, line| {
                dialog.child(div().px(px(18.)).pb(px(8.)).child(ui::error_line(line, palette)))
            })
            .child(foot);
        // The column holds the height the dialog may take (a definite height, so the dialog's `max_h_full` resolves and
        // its body scrolls).
        let column = v_flex().h(relative(0.9)).items_center().child(dialog);
        div()
            .id("new-bot-overlay")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .bg(palette.scrim)
            .flex()
            .items_start()
            .justify_center()
            .pt(px(56.))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close(cx)))
            .child(column)
    }
}
