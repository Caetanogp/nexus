//! The New bot dialog (canvas 02 "Make a bot": the form, adding a trigger, when the form says no). One short form:
//! name and look, the job, when it runs, the coding agent, where it works, the owner and who can see it. Limits and
//! the rest change later in the bot's Overview. Create sends through the window's [`Bots`] model; the triggers are
//! saved once the bot is made, and the dialog then hands the new bot's id to the window to open.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bots::{BotAudience, BotOwnerKind};
use nexus_desktop_models::bots::{Bots, BotsEvent, WriteState};
use nexus_desktop_models::bots_rows::NewBot;
use nexus_desktop_models::bots_triggers::{AddKind, Every, GithubEvent, TriggerDraft};
use nexus_desktop_ui::facet::{Look, facet};
use nexus_desktop_ui::glass::FloatingGround;

use super::{palette, ui};
use crate::palette::Palette;

/// The coding agents a bot's sessions can run, as Gateway names them.
pub const AGENTS: [(&str, &str); 2] = [("claude", "Claude Code"), ("codex", "Codex")];

const WIDTH: f32 = 620.;
const SHEET: f32 = 300.;
/// Between the dialog and the Add menu or a trigger sheet, and from them to the window's edges.
const GAP: f32 = 12.;
const MARGIN: f32 = 16.;

/// Whether the Add menu and the trigger sheets fit beside the dialog in a window `width` wide. Then the dialog and the
/// panel center together as one row; else the panel opens over the dialog's right side, so it is never cut off.
pub fn pop_beside(width: f32) -> bool {
    width >= WIDTH + GAP + SHEET + 2. * MARGIN
}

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
}

/// The Add menu, then one kind's sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Adding {
    None,
    Menu,
    Sheet(AddKind),
}

/// The sheet's text fields, made once and cleared for each new trigger.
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
    projects: Vec<String>,
    company: bool,
    private: bool,
    triggers: Vec<TriggerDraft>,
    adding: Adding,
    /// The last frame's [`pop_beside`].
    beside: bool,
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
                if matches!(event, InputEvent::Change) && this.error.is_some() {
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
            projects,
            company: false,
            private: false,
            triggers: Vec::new(),
            adding: Adding::None,
            beside: true,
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

    /// Escape's first step: closes the Add menu or a trigger sheet. `false` when neither is open, so the window closes
    /// the dialog itself (`Workspace::new_bot_key`).
    pub fn close_panel(&mut self, cx: &mut Context<Self>) -> bool {
        if self.adding == Adding::None {
            return false;
        }
        self.adding = Adding::None;
        cx.notify();
        true
    }

    /// Whether the Add menu or a trigger sheet is open.
    pub fn panel_open(&self) -> bool {
        self.adding != Adding::None
    }

    /// Opens the Add menu, as its button does.
    pub fn open_add_menu(&mut self, cx: &mut Context<Self>) {
        self.adding = Adding::Menu;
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

    /// Create bot: the model checks and sends; a field to fix shows under it.
    pub fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy(cx) {
            return;
        }
        let draft = self.draft(cx);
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

    /// The sheet as a trigger draft.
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

    fn toggle_project(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(at) = self.projects.iter().position(|picked| picked == id) {
            self.projects.remove(at);
        } else {
            self.projects.push(id.to_string());
        }
        cx.notify();
    }

    fn render_looks(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        h_flex().gap(px(6.)).children(Look::ALL.into_iter().map(|look| {
            let picked = look == self.look;
            div()
                .id(SharedString::from(format!("new-bot-look-{}", look.key())))
                .size(px(36.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(9.))
                .cursor_pointer()
                .border_color(if picked { palette.strong } else { palette.border })
                .when(picked, |tile| tile.border_2())
                .when(!picked, |tile| tile.border_1().hover(|style| style.bg(palette.hover)))
                .child(facet(
                    SharedString::from(format!("new-bot-look-mark-{}", look.key())),
                    look,
                    22.,
                    palette.foreground,
                    false,
                ))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.look = look;
                    cx.notify();
                }))
        }))
    }

    fn render_triggers(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let head = h_flex()
            .child(div().flex_1().child(ui::label("When it runs", palette)))
            .child(
                ui::button("new-bot-add-trigger", "Add", palette).on_click(cx.listener(|this, _, _, cx| {
                    this.adding = if this.adding == Adding::None {
                        Adding::Menu
                    } else {
                        Adding::None
                    };
                    cx.notify();
                })),
            );
        let rows = self.triggers.iter().enumerate().map(|(at, trigger)| {
            let icon = match trigger.kind() {
                AddKind::Schedule => Lucide::Clock,
                AddKind::Github => Lucide::GitPullRequest,
                AddKind::Slack => Lucide::Hash,
                AddKind::Webhook => Lucide::Webhook,
            };
            h_flex()
                .h(px(44.))
                .px(px(10.))
                .gap(px(10.))
                .rounded(px(8.))
                .border_1()
                .border_color(palette.border)
                .child(ui::icon(icon, palette.icon))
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
                            if at < this.triggers.len() {
                                this.triggers.remove(at);
                            }
                            cx.notify();
                        })),
                )
        });
        v_flex().gap(px(6.)).child(head).children(rows).child(ui::footnote(
            "You can always message it too. It never runs on its own message.",
            palette,
        ))
    }

    fn render_menu(&self, palette: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let rows = AddKind::ALL.into_iter().map(|kind| {
            div()
                .id(SharedString::from(format!("new-bot-add-{}", kind.label())))
                .px(px(10.))
                .py(px(6.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|style| style.bg(palette.hover))
                .child(ui::two_lines(kind.label(), kind.detail(), palette))
                .on_click(cx.listener(move |this, _, window, cx| this.open_sheet(kind, window, cx)))
        });
        side_pop("new-bot-add-menu", self.beside, palette)
            .p(px(6.))
            .children(rows)
    }

    fn render_sheet(&self, kind: AddKind, palette: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let fields = &self.sheet;
        let body = match kind {
            AddKind::Schedule => v_flex()
                .gap(px(10.))
                .child(ui::field(
                    "How often",
                    h_flex().gap(px(6.)).children(Every::ALL.into_iter().map(|every| {
                        ui::chip(
                            SharedString::from(format!("new-bot-every-{}", every.label())),
                            every.label(),
                            every == self.every,
                            palette,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.every = every;
                            cx.notify();
                        }))
                    })),
                    palette,
                ))
                .when(self.every != Every::Hour, |body| {
                    body.child(ui::field(
                        format!("At ({})", self.setup.timezone),
                        ui::input_box(&fields.at, palette),
                        palette,
                    ))
                }),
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
                .child(ui::field("Branch", ui::input_box(&fields.branch, palette), palette))
                .child(ui::field(
                    "Repositories",
                    ui::input_box(&fields.repos, palette),
                    palette,
                )),
            AddKind::Slack => v_flex().child(ui::field("Channel", ui::input_box(&fields.channel, palette), palette)),
            AddKind::Webhook => v_flex().child(ui::footnote(
                "Nexus saves it, but does not give webhook URLs yet. Nothing can call it until it does.",
                palette,
            )),
        };
        side_pop("new-bot-sheet", self.beside, palette)
            .p(px(14.))
            .gap(px(12.))
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.strong)
                    .child(kind.label()),
            )
            .child(body)
            .child(ui::field("Ask it to", ui::input_box(&fields.prompt, palette), palette))
            .when_some(self.sheet_error, |sheet, line| {
                sheet.child(ui::error_line(line, palette))
            })
            .child(
                h_flex().justify_end().child(
                    ui::primary_button("new-bot-sheet-add", "Add trigger", palette)
                        .on_click(cx.listener(move |this, _, _, cx| this.add_trigger(kind, cx))),
                ),
            )
    }

    fn render_owner(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let org = self.setup.org_name.clone();
        let you =
            ui::chip("new-bot-owner-you", "You", !self.company, palette).on_click(cx.listener(|this, _, _, cx| {
                this.company = false;
                cx.notify();
            }));
        let company = if self.setup.admin {
            ui::chip("new-bot-owner-org", org.clone(), self.company, palette).on_click(cx.listener(|this, _, _, cx| {
                this.company = true;
                cx.notify();
            }))
        } else {
            ui::disabled_button("new-bot-owner-org", org.clone(), palette)
        };
        let help = match (self.setup.admin, self.company) {
            (false, _) => format!("Only {org} admins can make company bots. An admin can promote this one later."),
            (true, true) => format!("Runs on {org}'s budget as the GitHub App. Starts with an empty memory."),
            (true, false) => "Acts as you, on your plan.".into(),
        };
        let audience = |id: &'static str, label: &'static str, private: bool, cx: &mut Context<Self>| {
            ui::chip(id, label, self.private == private, palette).on_click(cx.listener(move |this, _, _, cx| {
                this.private = private;
                cx.notify();
            }))
        };
        h_flex()
            .items_start()
            .gap(px(14.))
            .child(
                v_flex()
                    .flex_1()
                    .gap(px(4.))
                    .child(ui::label("Owner", palette))
                    .child(h_flex().gap(px(6.)).child(you).child(company))
                    .child(ui::footnote(help, palette)),
            )
            .child(
                v_flex().gap(px(4.)).child(ui::label("Who can see it", palette)).child(
                    h_flex()
                        .gap(px(6.))
                        .child(audience("new-bot-see-projects", "Project members", false, cx))
                        .child(audience("new-bot-see-private", "Only me", true, cx)),
                ),
            )
    }

    fn render_form(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let error_under = |field: &'static str| {
            self.error
                .filter(|line| field_of(line) == field)
                .map(|line| ui::error_line(line, palette))
        };
        let agents = h_flex().gap(px(6.)).children(AGENTS.into_iter().map(|(key, label)| {
            ui::chip(
                SharedString::from(format!("new-bot-agent-{key}")),
                label,
                key == self.agent,
                palette,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.agent = key;
                cx.notify();
            }))
        }));
        let projects = h_flex()
            .flex_wrap()
            .gap(px(6.))
            .children(self.setup.projects.iter().map(|project| {
                let id = project.id.clone();
                let picked = self.projects.contains(&project.id);
                ui::chip(
                    SharedString::from(format!("new-bot-project-{}", project.id)),
                    project.name.clone(),
                    picked,
                    palette,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_project(&id, cx)))
            }));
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
                            .child(ui::input_box(&self.name, palette))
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
                            .rounded(px(8.))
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
            .child(
                v_flex()
                    .gap(px(4.))
                    .child(ui::label("Coding agent", palette))
                    .child(agents)
                    .children(error_under("agent")),
            )
            .when(!self.setup.projects.is_empty(), |form| {
                form.child(ui::field("Works in", projects, palette))
            })
            .child(self.render_owner(palette, cx))
            .children(error_under("owner"))
    }
}

/// Which field a form error sits under.
fn field_of(line: &str) -> &'static str {
    use nexus_desktop_models::bots_rows::NewBotError;
    match line {
        line if line == NewBotError::NoName.line() => "name",
        line if line == NewBotError::NoJob.line() => "job",
        line if line == NewBotError::NoAgent.line() => "agent",
        _ => "owner",
    }
}

/// A small floating panel by the dialog: the Add menu, or a trigger's sheet. `beside`: in the row next to the dialog,
/// 220 px below the dialog's top; else at the same height over the dialog's right side, inside its bounds.
fn side_pop(id: &'static str, beside: bool, palette: Palette) -> Stateful<Div> {
    let pop = v_flex().id(id).occlude();
    let pop = if beside {
        pop.flex_none().mt(px(220.))
    } else {
        pop.absolute().top(px(220.)).right(px(GAP))
    };
    pop.w(px(SHEET))
        .rounded(px(12.))
        .floating_ground(12., palette.pop, false, &palette)
        .shadow(palette.pop_shadow(palette.border))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

impl Render for NewBotForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(cx);
        self.beside = pop_beside(f32::from(window.viewport_size().width));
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
                    .rounded(px(6.))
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
            .child(div().flex_1())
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
        let pop = match self.adding {
            Adding::Menu => Some(self.render_menu(palette, cx).into_any_element()),
            Adding::Sheet(kind) => Some(self.render_sheet(kind, palette, cx).into_any_element()),
            Adding::None => None,
        };
        // Beside: the dialog and the panel center together, so neither runs past the window. Narrow: over the dialog.
        let (dialog, beside) = match pop {
            Some(pop) if self.beside => (dialog, Some(pop)),
            Some(pop) => (dialog.child(pop), None),
            None => (dialog, None),
        };
        // The row holds the height the dialog may take (a definite height, so the dialog's `max_h_full` resolves and
        // its body scrolls). It catches no clicks itself: one beside the dialog still reaches the scrim and closes.
        let row = h_flex()
            .h(relative(0.9))
            .items_start()
            .gap(px(GAP))
            .child(dialog)
            .children(beside);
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
            .child(row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The e2e run found the Add menu cut off at a 1280 px window: it hung past the dialog's centered edge.
    // The std attribute by path: `gpui_kit::*` brings GPUI's own `test` into scope.
    #[::core::prelude::v1::test]
    fn the_panel_goes_beside_only_when_both_fit() {
        let need = WIDTH + GAP + SHEET + 2. * MARGIN;
        assert!(pop_beside(1280.));
        assert!(pop_beside(need));
        assert!(!pop_beside(need - 1.));
        assert!(!pop_beside(800.));
    }
}
