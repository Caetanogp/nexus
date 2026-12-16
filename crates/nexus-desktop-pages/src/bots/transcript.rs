//! The bot page's chat, drawn with the session's transcript (`nexus_desktop_composer::transcript`): each run's message,
//! then what its own session did, in the session's rows, column and widths. Under each run sits its foot: its state as
//! its card said it, Read-only, Stop while its agent works, and "Show this run" for an older run not read yet. A run
//! the person may not read (a company bot's, one on a computer, one with history off) shows its outcome line instead.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

use gpui_kit::base::text::{MarkdownNode, MarkdownParseContext, MarkdownPlugin, markdown_ast as mdast};
use gpui_kit::component::text::TextViewState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bot_sessions::RunCard;
use nexus_client::bots::BotRunStatus;
use nexus_desktop_composer::transcript::{self, RowIds, RowState, TranscriptHost, TranscriptList};
use nexus_desktop_composer::{row_ids, transcript_lines};
use nexus_desktop_core::chat_width::GUTTERS;
use nexus_desktop_models::bots::WriteState;
use nexus_desktop_models::bots::runs::{RunLog, can_stop, run_session};
use nexus_desktop_models::bots_run_state::said;
use nexus_desktop_models::code_blocks::Block;
use nexus_desktop_services::clock::now_ms;
use nexus_desktop_sessions::now_line;
use nexus_desktop_ui::buttons::ghost_button;
use nexus_desktop_ui::facet::{Look, facet};
use nexus_workbench::event::SessionAgent;

use super::run_blocks::{ChatBlocks, chat_blocks, ms};
use super::{BotPage, run_facts};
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
}

impl BotChat {
    pub(super) fn list(&self) -> &TranscriptList {
        &self.list
    }
}

/// One run's foot, as it draws.
#[derive(Clone, Hash)]
struct Foot {
    run: String,
    facts: String,
    read_only: bool,
    answer: Option<String>,
    live: bool,
    stop: bool,
    stopping: bool,
    stop_failed: Option<String>,
    /// An older run not read yet: "Show this run".
    unread: bool,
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
}

impl BotPage {
    /// Bring the chat's blocks, text views and list up to date with the cards and what was read of each run.
    pub(super) fn sync_transcript(&mut self, palette: Palette, cx: &mut Context<Self>) {
        let bots = self.bots.read(cx);
        let cards = bots
            .chat(&self.id)
            .ready()
            .map(|chat| chat.cards.clone())
            .unwrap_or_default();
        let agent = bots.bot(&self.id).and_then(|bot| SessionAgent::parse(&bot.agent));
        let fresh = chat_blocks(&cards, |run| bots.run_log(run));
        let chat = &mut self.transcript;
        chat.agent = agent;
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
                self.working(cx).map(|(run, _)| run),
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
        if let Some((place, _)) = self
            .transcript
            .list
            .row(ix)
            .filter(|_| ix < self.transcript.chat.blocks.len())
        {
            let place = place.clone();
            let row = transcript::item(self, ix, &place, p, cx);
            let foot = self.foot_at(ix, cx).map(|foot| self.render_foot(foot, p, cx));
            return column.child(row).children(foot).into_any_element();
        }
        column
            .children(self.render_working(p, cx))
            .child(div().h(self.dock_height.room() + px(20.)).flex_none())
            .into_any_element()
    }

    /// The foot of the run whose last row is `ix`.
    fn foot_at(&self, ix: usize, cx: &App) -> Option<Foot> {
        let run = &self.transcript.chat.foot(ix)?.run;
        let bots = self.bots.read(cx);
        let cards = &bots.chat(&self.id).ready()?.cards;
        let card = cards.iter().find(|card| card.run.id == *run)?;
        let said = said(bots.bot(&self.id)?, card, cards, now_ms());
        let log = bots.run_log(run);
        let stopping = bots.stopping(run);
        let read = matches!(log, RunLog::Read(read) if !read.events.is_empty());
        Some(Foot {
            run: run.clone(),
            facts: run_facts(card, &said),
            read_only: card.run.read_only,
            answer: if read { None } else { said.line },
            live: nexus_desktop_models::bots::chat::live(card.run.status),
            stop: can_stop(card, log),
            stopping: *stopping == WriteState::Sending,
            stop_failed: match stopping {
                WriteState::Failed(line) => Some(line.clone()),
                _ => None,
            },
            unread: matches!(log, RunLog::Unread | RunLog::Failed) && run_session(card).is_some() && !live_status(card),
        })
    }

    fn render_foot(&self, foot: Foot, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let bot = self.bots.read(cx).bot(&self.id).cloned();
        let mark = bot.map(|bot| {
            facet(
                SharedString::from(format!("bot-run-mark-{}", foot.run)),
                Look::of(bot.avatar.as_deref(), &bot.id),
                14.,
                p.foreground,
                foot.live,
            )
        });
        let run = foot.run.clone();
        let stop = foot.stop.then(|| {
            let run = run.clone();
            ghost_button(SharedString::from(format!("bot-run-stop-{run}")), "Stop", p)
                .debug_selector(|| "bot-run-stop".into())
                .when(foot.stopping, |button| button.opacity(0.5))
                .when(!foot.stopping, |button| {
                    button.on_click(cx.listener(move |this, _, _, cx| {
                        let id = this.id.clone();
                        this.bots.update(cx, |bots, cx| bots.stop_run(&id, &run, cx));
                    }))
                })
        });
        let show = foot.unread.then(|| {
            let run = run.clone();
            ghost_button(SharedString::from(format!("bot-run-show-{run}")), "Show this run", p)
                .debug_selector(|| "bot-run-show".into())
                .on_click(cx.listener(move |this, _, _, cx| {
                    let id = this.id.clone();
                    this.bots.update(cx, |bots, cx| bots.read_run(&id, &run, cx));
                }))
        });
        v_flex()
            .debug_selector(move || format!("bot-run-foot-{run}"))
            .w_full()
            .pt(px(10.))
            .gap(px(4.))
            .child(
                h_flex()
                    .gap(px(8.))
                    .children(mark)
                    .child(div().text_size(px(12.)).text_color(p.faint).child(foot.facts))
                    .when(foot.read_only, |row| {
                        row.child(ui::scope_tag(gpui_kit::assets::IconName::Lock, "Read-only", p))
                    })
                    .child(div().flex_1())
                    .children(show)
                    .children(stop),
            )
            .children(foot.answer.map(|line| {
                div()
                    .text_size(px(13.5))
                    .text_color(if foot.live { p.muted } else { p.foreground })
                    .child(line)
            }))
            .children(foot.stop_failed.map(|line| ui::error_line(line, p)))
            .into_any_element()
    }

    /// The run at work whose session is read, and when it started.
    fn working(&self, cx: &App) -> Option<(String, Instant)> {
        let segment = self.transcript.chat.segments.last()?;
        let bots = self.bots.read(cx);
        let card = bots
            .chat(&self.id)
            .ready()?
            .cards
            .iter()
            .find(|card| card.run.id == segment.run)?;
        if card.run.status != BotRunStatus::Running || !matches!(bots.run_log(&card.run.id), RunLog::Read(_)) {
            return None;
        }
        Some((card.run.id.clone(), started(card)))
    }

    /// The now line under the run at work, as the session's: what its agent does, and for how long.
    fn render_working(&self, p: Palette, cx: &App) -> Option<AnyElement> {
        let (run, since) = self.working(cx)?;
        let segment = self.transcript.chat.segments.last()?;
        let blocks = &self.transcript.chat.blocks[segment.first..=segment.last];
        let (now, verb, target) = now_line::now_line(
            None,
            false,
            now_line::now_doing(blocks),
            now_line::thought_summary(blocks),
        );
        Some(
            div()
                .pt(px(14.))
                .child(transcript_lines::working_line(
                    now,
                    verb,
                    target,
                    since,
                    false,
                    now_line::turn_seed(&run, blocks),
                    p,
                ))
                .into_any_element(),
        )
    }
}

fn live_status(card: &RunCard) -> bool {
    nexus_desktop_models::bots::chat::live(card.run.status)
}

/// When `card`'s run started, on this computer's clock.
fn started(card: &RunCard) -> Instant {
    let started = card.run.started_at.as_deref().map_or(0, ms);
    let ago = (chrono::Utc::now().timestamp_millis() - started).max(0) as u64;
    Instant::now()
        .checked_sub(Duration::from_millis(ago))
        .unwrap_or_else(Instant::now)
}

#[cfg(test)]
#[path = "transcript_tests.rs"]
mod tests;
