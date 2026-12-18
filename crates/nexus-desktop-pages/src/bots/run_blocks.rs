//! A bot's chat as the session transcript's blocks: each run, oldest first, is the person's message (or a trigger's
//! notice), then what its own session did. The bot page draws them with the session's rows (`transcript.rs`).

use nexus_client::bot_sessions::{RunCard, RunReasonCode};
use nexus_client::bots::BotRunStatus;
use nexus_desktop_models::bots::chat::live;
use nexus_desktop_models::bots::runs::RunLog;
use nexus_desktop_models::code_blocks::Block;
use nexus_desktop_sessions::code;
use nexus_desktop_sessions::machines::OMITTED;
use nexus_desktop_sessions::transcript_reading::Receipt;
use nexus_workbench::event::{TurnStatus, WbEvent};

/// Each run's rows number from `run << RUN_BITS`, so two runs never share a row's number.
const RUN_BITS: u32 = 32;

/// The row of a run no person's message started.
pub const TRIGGERED: &str = "A trigger started this run.";

/// One run's rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub run: String,
    /// Its first row and its last, which its foot goes under.
    pub first: usize,
    pub last: usize,
    /// It is queued or at work.
    pub live: bool,
    /// Its message's number, when a person's message started it.
    pub message: Option<i64>,
    pub receipt: Receipt,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChatBlocks {
    pub blocks: Vec<Block>,
    /// Oldest first.
    pub segments: Vec<Segment>,
}

impl ChatBlocks {
    /// The run row `ix` belongs to.
    pub fn segment(&self, ix: usize) -> Option<&Segment> {
        self.segments
            .iter()
            .find(|segment| (segment.first..=segment.last).contains(&ix))
    }

    /// The receipt of the person's message numbered `seq`.
    pub fn receipt(&self, seq: i64) -> Option<Receipt> {
        self.segments
            .iter()
            .find(|segment| segment.message == Some(seq))
            .map(|segment| segment.receipt)
    }

    /// The run whose foot goes under row `ix`.
    pub fn foot(&self, ix: usize) -> Option<&Segment> {
        self.segments.iter().find(|segment| segment.last == ix)
    }
}

/// The rows of `cards` (newest first, as Gateway answers), with what `log` read of each run. `shown` says which runs
/// are in the chat: a message still on the composer's queue, or taken back, is not.
pub fn chat_blocks<'a>(
    cards: &[RunCard],
    shown: impl Fn(&RunCard) -> bool,
    log: impl Fn(&str) -> &'a RunLog,
) -> ChatBlocks {
    let mut chat = ChatBlocks::default();
    for (n, card) in cards.iter().rev().enumerate().filter(|(_, card)| shown(card)) {
        let base = (n as i64 + 1) << RUN_BITS;
        let first = chat.blocks.len();
        chat.blocks.push(match &card.message {
            Some(text) => Block::User {
                seq: base,
                at: ms(&card.run.queued_at),
                text: text.clone(),
                from: None,
                rewound: false,
                images: 0,
                image_data: Vec::new(),
            },
            None => Block::Notice(TRIGGERED.into()),
        });
        let mut blocks = run_blocks(log(&card.run.id), base);
        if card
            .reason
            .as_ref()
            .is_some_and(|reason| reason.code == RunReasonCode::BudgetLimit)
        {
            drop_budget_errors(&mut blocks);
        }
        chat.blocks.extend(blocks);
        chat.segments.push(Segment {
            run: card.run.id.clone(),
            first,
            last: chat.blocks.len() - 1,
            live: live(card.run.status),
            message: card.message.is_some().then_some(base),
            receipt: receipt(card, log(&card.run.id)),
        });
    }
    chat
}

/// Where `card`'s message stands with the bot: read at the first event of its own session after its prompt, which the
/// agent answers to. The run's start says only that its machine is up. A run whose steps are not here was read once it
/// answered.
pub fn receipt(card: &RunCard, log: &RunLog) -> Receipt {
    let events = log.events();
    let prompt = events
        .iter()
        .position(|(_, _, event)| matches!(event, Some(WbEvent::User { .. })));
    if let Some((_, at, _)) = prompt.and_then(|prompt| events.get(prompt + 1)) {
        return Receipt::Read(Some(*at));
    }
    match card.run.status {
        BotRunStatus::Done | BotRunStatus::NeedsDecision => {
            let ended = card.run.ended_at.as_deref().map(ms).filter(|at| *at > 0);
            Receipt::Read(ended.filter(|_| matches!(log, RunLog::Closed(_))))
        }
        _ => Receipt::Sent,
    }
}

/// What run `log` did, numbered from `base`. The first message is the prompt Gateway put together from the person's
/// message and the bot's instructions: the person's own message stands for it. An approval shows on the run's state,
/// not as a row a person could answer here.
fn run_blocks(log: &RunLog, base: i64) -> Vec<Block> {
    let mut prompt = true;
    let events = log.events().iter().filter_map(|(seq, at, event)| {
        if prompt && matches!(event, Some(WbEvent::User { .. })) {
            prompt = false;
            return None;
        }
        let event = event
            .clone()
            .unwrap_or_else(|| nexus_workbench::event::NoticeKind::Omitted.notice(OMITTED));
        Some((base + seq, *at, event))
    });
    code::blocks_at(events.collect::<Vec<_>>())
        .into_iter()
        .filter(|block| !matches!(block.inner(), Block::Queued { .. } | Block::Approval { .. }))
        .collect()
}

/// A run the budget refused shows one note under it (`bots_run_state`). Its error, a notice with the same text, the
/// agent's own "API Error" answer and its failed turn's line would say it again in raw words.
fn drop_budget_errors(blocks: &mut Vec<Block>) {
    let errors: Vec<String> = blocks
        .iter()
        .filter_map(|block| match block.inner() {
            Block::Error(text, _) => Some(text.clone()),
            _ => None,
        })
        .collect();
    blocks.retain(|block| match block.inner() {
        Block::Error(..) => false,
        Block::Notice(text) => !errors.contains(text),
        Block::Text(text) => !text.trim_start().starts_with(API_ERROR),
        Block::Turn { status, .. } => *status == TurnStatus::Completed,
        _ => true,
    });
}

/// How Claude Code words a refused model call in its answer: "API Error: 402 …".
const API_ERROR: &str = "API Error:";

/// `time` (RFC 3339) in ms since 1970; 0 when it does not read.
pub fn ms(time: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(time).map_or(0, |time| time.timestamp_millis())
}

#[cfg(test)]
#[path = "run_blocks_tests.rs"]
mod tests;
