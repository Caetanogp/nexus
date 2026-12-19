//! The bot page's chat, drawn with the session's transcript (`nexus_desktop_composer::transcript`): each run's message,
//! then what its own session did, in the session's rows, column and widths. The message has the session's checks, and the
//! run at work has the session's live line. A finished run says nothing more: its answer is the end. Under a run sits a
//! foot only when there is something to say or do: what stopped it or what it waits for, Read-only, and "Show this run"
//! for an older run not read yet. A run the person may not read (a company bot's, one on a computer, one with history
//! off) shows its outcome line instead, and why its steps are hidden (design "Bot chat: runs you can't read").

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::text::{MarkdownNode, MarkdownParseContext, MarkdownPlugin, markdown_ast as mdast};
use gpui_kit::component::text::TextViewState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bot_sessions::RunCard;
use nexus_client::bots::BotOwnerKind;
use nexus_desktop_code_view::transcript_parts::render_receipt;
use nexus_desktop_composer::transcript::{
    self, Message, MessageSlots, RowIds, RowState, TranscriptHost, TranscriptList,
};
use nexus_desktop_composer::{row_ids, transcript_lines};
use nexus_desktop_core::chat_width::GUTTERS;
use nexus_desktop_models::bots::runs::{RunLog, run_session};
use nexus_desktop_models::bots_run_state::{Act, Line, Note, Place, Standing, due_ms, stand};
use nexus_desktop_models::code_blocks::Block;
use nexus_desktop_services::clock::now_ms;
use nexus_desktop_sessions::now_line;
use nexus_desktop_sessions::transcript_reading::Receipt;
use nexus_desktop_ui::buttons::ghost_button;
use nexus_desktop_ui::motion;
use nexus_workbench::event::SessionAgent;
use nexus_workbench::plans::PlanUsage;

use super::BotPage;
use super::closed_line::closed_line;
use super::run_blocks::{ChatBlocks, chat_blocks, ms};
use super::who_pays::PlanFix;
use crate::palette::Palette;
use crate::ui;

/// A bot's answers name no file of this computer: no file chips.
pub struct NoFiles;

impl MarkdownPlugin for NoFiles {
    fn name(&self) -> &str {
        "bot-no-files"
    }

    fn parse(&self, _: &mdast::Node, _: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        None
    }
}

/// What the chat draws: its blocks and runs, the rows' open states, the list, and the answers' text views.
#[derive(Default)]
pub(super) struct BotChat {
    chat: ChatBlocks,
    rows: RowState,
    list: TranscriptList,
    texts: HashMap<usize, Entity<TextViewState>>,
    /// The bot's agent, for a turn whose events do not name one.
    agent: Option<SessionAgent>,
    /// The runs the person asked to show, and when the chat saw Gateway refuse each.
    asked: HashMap<String, Option<Instant>>,
}

/// "Show this run" on a run's foot (design board M1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Show {
    Hidden,
    /// An older run not read yet, or whose read failed.
    Ready,
    /// The person asked, and the app reads it: the button dims after `motion::HOLD_OFF`.
    Reading,
    /// Gateway just refused it: the button fades out.
    Leaving,
}

/// How long after a refusal the foot moves: the button leaves, and the reason rises into place.
const REFUSED_MOTION: Duration = motion::SLOW;

impl BotChat {
    pub(super) fn list(&self) -> &TranscriptList {
        &self.list
    }
}

/// One run's foot, as it draws.
#[derive(Clone, Hash)]
struct Foot {
    run: String,
    read_only: bool,
    answer: Option<String>,
    note: Option<Note>,
    show: Show,
    /// Why its steps cannot be read, for a run the person may not read.
    closed: Option<String>,
    /// Gateway refused it just now, at the person's ask: the reason rises into place.
    arriving: bool,
    /// Where the next runs change model after this finished run. The run at work has its marks after its live line.
    marks: Vec<String>,
}

/// The line of the run at work, at the chat's end.
struct Live {
    run: String,
    /// Its machine or its agent starts: the bot did not read the message yet.
    starting: bool,
    since: Instant,
}

impl TranscriptHost for BotPage {
    type Files = NoFiles;
    const IDS: RowIds = row_ids!("bot");

    fn blocks(&self) -> &[Block] {
        &self.transcript.chat.blocks
    }

    fn state(&self) -> &RowState {
        &self.transcript.rows
    }

    fn parts_mut(&mut self) -> (&[Block], &mut RowState, &mut TranscriptList) {
        let chat = &mut self.transcript;
        (&chat.chat.blocks, &mut chat.rows, &mut chat.list)
    }

    fn list(&self) -> &TranscriptList {
        &self.transcript.list
    }

    fn text(&self, ix: usize) -> Option<Entity<TextViewState>> {
        self.transcript.texts.get(&ix).cloned()
    }

    fn files(&self, _: Palette) -> Option<NoFiles> {
        None
    }

    fn agent(&self, _: usize) -> SessionAgent {
        self.transcript.agent.unwrap_or(SessionAgent::Claude)
    }

    fn running(&self, ix: usize) -> bool {
        self.transcript.chat.segment(ix).is_some_and(|segment| segment.live)
    }

    /// A run's foot under its last row: it changes the row's height as the run's state does.
    fn extra(&self, ix: usize, cx: &App) -> u64 {
        let Some(foot) = self.foot_at(ix, cx) else {
            return 0;
        };
        let mut hasher = DefaultHasher::new();
        foot.hash(&mut hasher);
        hasher.finish()
    }

    /// The session's checks under the message.
    fn message_slots(&self, message: Message, palette: Palette, _: &mut Context<Self>) -> MessageSlots {
        let seq = message.seq;
        let receipt = self.transcript.chat.receipt(seq).map(|receipt| {
            Box::new(move |frame| render_receipt(seq, receipt, "the bot", frame, palette)) as transcript::ReceiptSlot
        });
        MessageSlots {
            receipt,
            ..Default::default()
        }
    }
}

impl BotPage {
    /// Where `card`'s run stands now. None while the bot is not known.
    pub(super) fn standing(&self, card: &RunCard, cx: &App) -> Option<Standing> {
        let bots = self.bots.read(cx);
        let cards = &bots.chat(&self.id).ready()?.cards;
        let read = matches!(bots.run_log(&card.run.id), RunLog::Read(read) if !read.events.is_empty());
        Some(stand(bots.bot(&self.id)?, card, cards, read, now_ms()))
    }

    /// Bring the chat's blocks, text views and list up to date with the cards and what was read of each run.
    pub(super) fn sync_transcript(&mut self, palette: Palette, cx: &mut Context<Self>) {
        let bots = self.bots.read(cx);
        let cards = bots
            .chat(&self.id)
            .ready()
            .map(|chat| chat.cards.clone())
            .unwrap_or_default();
        let agent = bots.bot(&self.id).and_then(|bot| SessionAgent::parse(&bot.agent));
        let shown = |card: &RunCard| {
            self.standing(card, cx)
                .is_none_or(|standing| standing.place == Place::Chat)
        };
        let fresh = chat_blocks(&cards, shown, |run| bots.run_log(run));
        let chat = &mut self.transcript;
        chat.agent = agent;
        for (run, refused) in chat.asked.iter_mut() {
            if refused.is_none() && matches!(bots.run_log(run), RunLog::Closed(_)) {
                *refused = Some(Instant::now());
            }
        }
        if fresh != chat.chat {
            for (ix, block) in fresh.blocks.iter().enumerate() {
                let Block::Text(text) = block else {
                    continue;
                };
                match chat.texts.get(&ix) {
                    Some(view) => view.update(cx, |view, cx| view.set_text(text, cx)),
                    None => {
                        let view = cx.new(|cx| TextViewState::markdown(text, cx));
                        chat.texts.insert(ix, view);
                    }
                }
            }
            chat.chat = fresh;
        }
        let tail = {
            let mut hasher = DefaultHasher::new();
            (
                self.live(cx).map(|live| (live.run, live.starting)),
                self.live_marks(cx),
                f32::from(self.dock_height.room()).to_bits(),
            )
                .hash(&mut hasher);
            hasher.finish()
        };
        transcript::sync(self, palette, tail, cx);
    }

    /// One item of the chat's list in the session's column: a block's row with its run's foot under the last, or the
    /// tail after the last row.
    pub(super) fn transcript_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.transcript.list.palette().unwrap_or_else(|| crate::palette(cx));
        let width = crate::chat_width::of(window.window_handle().window_id()).column;
        let column = v_flex()
            .debug_selector(|| "bot-chat-column".into())
            .w_full()
            .max_w(px(width + GUTTERS))
            .mx_auto()
            .px(px(GUTTERS / 2.))
            .when(ix == 0, |column| column.pt(px(28.)));
        let place = self
            .transcript
            .list
            .row(ix)
            .filter(|_| ix < self.transcript.chat.blocks.len())
            .map(|(place, _)| place.clone());
        let column = match place {
            Some(place) => {
                let row = transcript::item(self, ix, &place, p, cx);
                let foot = self.foot_at(ix, cx).map(|foot| self.render_foot(foot, p, cx));
                column.child(row).children(foot)
            }
            None => {
                let (run, marks) = self.live_marks(cx);
                column
                    .children(self.render_live(p, cx))
                    .children(render_marks(&run, marks, p))
                    .child(div().h(self.dock_height.room() + px(20.)).flex_none())
            }
        };
        // The list lays each item out as a root, where auto margins do nothing: the column centres in a full-width
        // parent, as the session's rows do.
        div().w_full().child(column).into_any_element()
    }

    /// The foot of the run whose last row is `ix`. None when there is nothing to say or do.
    fn foot_at(&self, ix: usize, cx: &App) -> Option<Foot> {
        let run = &self.transcript.chat.foot(ix)?.run;
        let bots = self.bots.read(cx);
        let cards = &bots.chat(&self.id).ready()?.cards;
        let card = cards.iter().find(|card| card.run.id == *run)?;
        let log = bots.run_log(run);
        let read = matches!(log, RunLog::Read(read) if !read.events.is_empty());
        // The turn's own row says "Stopped" for a run the person ended.
        let note = match self.standing(card, cx)?.line {
            Line::Note(note) if !log.stopped() => Some(note),
            _ => None,
        };
        let live = live_status(card);
        let asked = self.transcript.asked.get(run);
        let arriving = asked
            .copied()
            .flatten()
            .is_some_and(|refused| refused.elapsed() < REFUSED_MOTION);
        let show = match log {
            RunLog::Unread | RunLog::Failed if run_session(card).is_some() && !live => Show::Ready,
            RunLog::Reading if asked.is_some() => Show::Reading,
            RunLog::Closed(_) if arriving => Show::Leaving,
            _ => Show::Hidden,
        };
        // A company bot's session is the bot's own: Gateway refuses it to members.
        let company = bots
            .bot(&self.id)
            .filter(|bot| bot.owner_kind == BotOwnerKind::Company)
            .map(|_| self.org_name.as_ref());
        let foot = Foot {
            run: run.clone(),
            read_only: card.run.read_only,
            answer: card.run.outcome_line.clone().filter(|_| !read && note.is_none()),
            note,
            show,
            closed: match log {
                RunLog::Closed(why) => Some(closed_line(*why, company, live)),
                _ => None,
            },
            arriving,
            marks: if live {
                Vec::new()
            } else {
                self.model_marks_after(run, cx)
            },
        };
        let empty = !foot.read_only
            && foot.answer.is_none()
            && foot.note.is_none()
            && foot.closed.is_none()
            && foot.show == Show::Hidden
            && foot.marks.is_empty();
        (!empty).then_some(foot)
    }

    fn render_foot(&self, foot: Foot, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let run = foot.run.clone();
        let button = ghost_button(SharedString::from(format!("bot-run-show-{run}")), "Show this run", p);
        let show = match foot.show {
            Show::Hidden => None,
            Show::Ready => {
                let run = run.clone();
                Some(
                    button
                        .debug_selector(|| "bot-run-show".into())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.transcript.asked.insert(run.clone(), None);
                            let id = this.id.clone();
                            this.bots.update(cx, |bots, cx| bots.read_run(&id, &run, cx));
                        }))
                        .into_any_element(),
                )
            }
            Show::Reading => Some(
                held_dim(
                    button.debug_selector(|| "bot-run-show-reading".into()),
                    SharedString::from(format!("bot-run-show-dim-{run}")),
                )
                .into_any_element(),
            ),
            Show::Leaving => Some(
                motion::fade_out(
                    button.debug_selector(|| "bot-run-show-leaving".into()),
                    SharedString::from(format!("bot-run-show-out-{run}")),
                )
                .into_any_element(),
            ),
        };
        let closed = foot.closed.map(|line| {
            let why = h_flex()
                .debug_selector(|| "bot-run-closed".into())
                .gap(px(8.))
                .child(ui::icon(Lucide::Lock, p.faint).size(px(14.)))
                .child(div().text_size(px(13.)).text_color(p.muted).child(line));
            if foot.arriving {
                motion::arrive(why, SharedString::from(format!("bot-run-closed-{run}")), 4.).into_any_element()
            } else {
                why.into_any_element()
            }
        });
        let row = (foot.read_only || show.is_some()).then(|| {
            h_flex()
                .gap(px(8.))
                .when(foot.read_only, |row| {
                    row.child(ui::scope_tag(Lucide::Lock, "Read-only", p))
                })
                .child(div().flex_1())
                .children(show)
        });
        let note = foot.note.map(|note| self.render_note(&run, note, p, cx));
        let marks = render_marks(&run, foot.marks, p);
        v_flex()
            .debug_selector(move || format!("bot-run-foot-{run}"))
            .w_full()
            .pt(px(10.))
            .gap(px(4.))
            .children(
                foot.answer
                    .map(|line| div().text_size(px(13.5)).text_color(p.foreground).child(line)),
            )
            .children(note)
            .children(closed)
            .children(row)
            .children(marks)
            .into_any_element()
    }

    /// The marks after the chat's last run while it is queued or at work: they sit under its live line.
    fn live_marks(&self, cx: &App) -> (String, Vec<String>) {
        let Some(segment) = self.transcript.chat.segments.last() else {
            return (String::new(), Vec::new());
        };
        let bots = self.bots.read(cx);
        let live = bots
            .chat(&self.id)
            .ready()
            .and_then(|chat| chat.cards.iter().find(|card| card.run.id == segment.run))
            .is_some_and(live_status);
        let marks = if live {
            self.model_marks_after(&segment.run, cx)
        } else {
            Vec::new()
        };
        (segment.run.clone(), marks)
    }

    /// What happened to a run, or what it waits for, with the one thing to do about it.
    fn render_note(&self, run: &str, note: Note, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let (icon, ink) = if note.trouble {
            (Lucide::TriangleAlert, p.destructive)
        } else {
            (Lucide::Clock, p.faint)
        };
        let act = note.act.filter(|act| self.offers(*act, run, cx));
        let (press, detail) = match act {
            Some(act) => self.press(act, note.detail, cx),
            None => (None, note.detail),
        };
        let act = press.map(|press| {
            let (id, label) = press.words();
            let button =
                ghost_button(SharedString::from(format!("{id}-{run}")), label, p).debug_selector(move || id.into());
            match press {
                // Its approval waits in the browser: the button stays, greyed, until the person approves.
                Press::Waiting => button.opacity(nexus_desktop_ui::menu::UNAVAILABLE),
                press => {
                    let target = run.to_string();
                    button.on_click(
                        cx.listener(move |this, _, window, cx| this.press_note(press.clone(), &target, window, cx)),
                    )
                }
            }
        });
        h_flex()
            .debug_selector(|| "bot-run-note".into())
            .w_full()
            .items_start()
            .gap(px(12.))
            .child(div().pt(px(3.)).child(ui::icon(icon, ink).size(px(14.))))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.))
                    .child(div().text_color(p.foreground).child(note.title))
                    .children(detail.map(|line| div().text_color(p.muted).child(line))),
            )
            .children(act)
            .into_any_element()
    }

    /// Whether the person can do `act` on run `run` now.
    fn offers(&self, act: Act, run: &str, cx: &App) -> bool {
        let bots = self.bots.read(cx);
        match act {
            Act::TakeBack => bots.takes_back() && !bots.taking_back(run),
            Act::SendAgain => self.composing(cx).ready,
            Act::SwitchAccount | Act::Connect => true,
            // Only where the strip lets the person pick the plan.
            Act::UsePlan => bots
                .bot(&self.id)
                .and_then(|bot| self.pay_strip(bot, cx))
                .is_some_and(|strip| strip.locked.is_none()),
        }
    }

    /// The note's button for `act`, and its detail line. Connect and Use Claude plan read the login the bot's run takes:
    /// Set up in place while it has no cloud approval, Sign in with no Claude login here (boards N2 and N3).
    fn press(&self, act: Act, detail: Option<String>, cx: &App) -> (Option<Press>, Option<String>) {
        let fix = match act {
            Act::Connect | Act::UsePlan => self.plan_fix(cx),
            _ => return (Some(Press::Act(act)), detail),
        };
        let waiting = Some("Approve in your browser…".to_string());
        match (act, fix) {
            (_, PlanFix::SignIn) => (Some(Press::SignIn), detail),
            (_, PlanFix::SettingUp) => (Some(Press::Waiting), waiting),
            (Act::Connect, PlanFix::SetUp { login, name }) => (
                Some(Press::SetUp(login)),
                Some(format!(
                    "{name} is not set up on Cloud. Or change who pays in the gauge."
                )),
            ),
            (Act::Connect, PlanFix::Ready(_)) => (None, Some("It starts on your Claude plan soon.".into())),
            (_, PlanFix::SetUp { login, name }) => (
                Some(Press::SetUp(login)),
                Some(join(
                    detail,
                    format!("Set up {name} on Cloud to run it on your Claude plan."),
                )),
            ),
            (_, PlanFix::Ready(name)) => (
                Some(Press::Act(act)),
                Some(join(detail, format!("Your Claude plan ({name}) can run it now."))),
            ),
            (_, PlanFix::Unread) => (Some(Press::Act(act)), detail),
        }
    }

    fn press_note(&mut self, press: Press, run: &str, window: &mut Window, cx: &mut Context<Self>) {
        match press {
            Press::Act(act) => self.act(act, run, window, cx),
            Press::SetUp(login) => self.set_up_login(login, window, cx),
            Press::SignIn => self.open_page(crate::PageId::Agents, window, cx),
            Press::Waiting => {}
        }
    }

    fn act(&mut self, act: Act, run: &str, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::SwitchAccount => return self.open_accounts(window, cx),
            Act::Connect => return self.open_page(crate::PageId::Cloud, window, cx),
            Act::UsePlan => return self.use_plan(cx),
            Act::TakeBack | Act::SendAgain => {}
        }
        let id = self.id.clone();
        self.bots.update(cx, |bots, cx| match act {
            Act::TakeBack => bots.take_back(&id, run, false, cx),
            Act::SendAgain => {
                let cards = bots
                    .chat(&id)
                    .ready()
                    .map(|chat| chat.cards.as_slice())
                    .unwrap_or_default();
                let card = cards.iter().find(|card| card.run.id == run);
                if let Some(text) = card.and_then(|card| card.message.clone()) {
                    // A message that does not check out shows its line in the box.
                    let _ = bots.send(&id, &text, cx);
                }
            }
            Act::SwitchAccount | Act::Connect | Act::UsePlan => {}
        });
    }

    /// The run that starts or works now: the chat's last, because a bot runs one thing at a time.
    fn live(&self, cx: &App) -> Option<Live> {
        let segment = self.transcript.chat.segments.last()?;
        let bots = self.bots.read(cx);
        let cards = &bots.chat(&self.id).ready()?.cards;
        let card = cards.iter().find(|card| card.run.id == segment.run)?;
        let starting = match self.standing(card, cx)?.line {
            Line::Starting => true,
            // A run whose steps are closed to the person never says when its agent read the message.
            Line::Working => {
                segment.receipt == Receipt::Sent && !matches!(bots.run_log(&segment.run), RunLog::Closed(_))
            }
            Line::None | Line::Note(_) => return None,
        };
        let since = card.run.started_at.as_deref().map(ms).filter(|at| *at > 0);
        Some(Live {
            run: segment.run.clone(),
            starting,
            since: ago(since.or_else(|| due_ms(&card.run, cards)).unwrap_or_else(now_ms)),
        })
    }

    /// The session's live line at the chat's end: "Starting…", then what the agent does, and for how long.
    fn render_live(&self, p: Palette, cx: &App) -> Option<AnyElement> {
        let live = self.live(cx)?;
        let segment = self.transcript.chat.segments.last()?;
        let blocks = &self.transcript.chat.blocks[segment.first..=segment.last];
        let start = live.starting.then(|| ("Starting…".to_string(), None));
        let (now, verb, target) = now_line::now_line(
            start,
            false,
            now_line::now_doing(blocks),
            now_line::thought_summary(blocks),
        );
        Some(
            div()
                .debug_selector(|| "bot-live-line".into())
                .pt(px(14.))
                .child(transcript_lines::working_line(
                    now,
                    verb,
                    target,
                    live.since,
                    false,
                    now_line::turn_seed(&live.run, blocks),
                    p,
                ))
                .into_any_element(),
        )
    }
}

/// The session's divider with "Next runs use …", 16 px under what comes before it (design board C3). It fades in over
/// `motion::fade_in` when the pick lands.
fn render_marks(run: &str, marks: Vec<String>, p: Palette) -> Vec<AnyElement> {
    marks
        .into_iter()
        .enumerate()
        .map(|(ix, words)| {
            let id = SharedString::from(format!("bot-model-mark-{run}-{ix}"));
            let row = div()
                .debug_selector(|| "bot-model-mark".into())
                .w_full()
                .pt(px(10.))
                .child(transcript_lines::notice_row(ix, words, p));
            motion::fade_in(row, id).into_any_element()
        })
        .collect()
}

/// What a run note's button does.
#[derive(Clone)]
enum Press {
    Act(Act),
    /// Ask for the login's cloud approval in the browser.
    SetUp(PlanUsage),
    /// No Claude login here: Settings › Agents, where one signs in.
    SignIn,
    /// The approval waits in the browser: the button greys out.
    Waiting,
}

impl Press {
    /// The button's selector and its label.
    fn words(&self) -> (&'static str, &'static str) {
        match self {
            Press::Act(Act::TakeBack) => ("bot-run-take-back", "Take back"),
            Press::Act(Act::SendAgain) => ("bot-run-send-again", "Send again"),
            Press::Act(Act::SwitchAccount) => ("bot-run-switch-account", "Switch account"),
            Press::Act(Act::Connect) => ("bot-run-connect", "Connect"),
            Press::Act(Act::UsePlan) => ("bot-run-use-plan", "Use Claude plan"),
            Press::SetUp(_) | Press::Waiting => ("bot-run-set-up", "Set up"),
            Press::SignIn => ("bot-run-sign-in", "Sign in"),
        }
    }
}

/// A note's detail with one more sentence after it.
fn join(detail: Option<String>, more: String) -> String {
    match detail {
        Some(detail) => format!("{detail} {more}"),
        None => more,
    }
}

fn live_status(card: &RunCard) -> bool {
    nexus_desktop_models::bots::chat::live(card.run.status)
}

/// The moment `at` (ms since 1970), on this computer's clock.
pub(super) fn ago(at: i64) -> Instant {
    let ago = Duration::from_millis((now_ms() - at).max(0) as u64);
    Instant::now().checked_sub(ago).unwrap_or_else(Instant::now)
}

/// "Show this run" while its run is read: it holds still for `motion::HOLD_OFF`, so a quick read shows no change, then
/// dims to half over `motion::HOVER`, as Stop does while it sends. Less motion dims it in place.
fn held_dim<E: IntoElement + Styled + 'static>(element: E, id: impl Into<ElementId>) -> impl IntoElement {
    let length = motion::HOLD_OFF + motion::HOVER;
    element.with_animation(id, Animation::new(length), move |element, delta| {
        let into = length.as_secs_f32() * delta - motion::HOLD_OFF.as_secs_f32();
        let t = motion::standard((into / motion::HOVER.as_secs_f32()).clamp(0., 1.));
        element.opacity(1. - 0.5 * t)
    })
}

#[cfg(test)]
#[path = "transcript_tests.rs"]
mod tests;
