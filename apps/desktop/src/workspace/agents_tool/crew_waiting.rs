//! The line under the transcript while the lead waits on its crew, as design "Session: live sub-agent line, animated
//! and expandable" (`pag_agecoBh37E1v` v4) draws it: the crew ring, "Waiting on 3 sub-agents, one needs you" and the
//! clock. A click opens it in place into the session's sub-agents, the canon's group rows under the line as their
//! head: open one in Overview, Review the one that needs you, stop one, or stop them all after one question
//! asked in the head. Open or closed is kept per session on the `Workspace`; it starts closed, and goes when the line
//! does. Its `Workspace` methods live in `crew_status.rs`.
use super::*;
use crate::code::AgentRow;
use crate::motion;
use crate::palette::Palette;
use gpui_kit::prelude::*;

/// The head's height and a row's (px).
pub(super) const HEAD: f32 = 32.;
pub(super) const ROW: f32 = 36.;
/// The foot under the rows ("+2 more · Open Overview ⌃6") and the rows' padding above and below it.
pub(super) const FOOT: f32 = 24.;
pub(super) const PAD_TOP: f32 = 2.;
pub(super) const PAD_BOTTOM: f32 = 6.;
/// Each row arrives this long after the one above it. A proposal: the canon has no stagger token.
pub(super) const STAGGER: Duration = Duration::from_millis(24);
/// How far a row rises as it arrives (px).
pub(super) const RISE: f32 = 4.;

/// One session's line: what it shows ([`LineState`]), its words, and the focus its keys need. It exists from when the
/// crew sync sees the lead wait on live sub-agents (or the line is first clicked) until the line goes away.
pub(in crate::workspace) struct CrewLine {
    pub(super) state: LineState,
    /// The head's words as the crew sync last saw them.
    pub(super) words: String,
    pub(super) focus: FocusHandle,
}

/// What the line shows: open or closed, Stop all asking, the row the keys rest on, and the motion's clocks.
#[derive(Clone, Copy, Debug)]
pub(super) struct LineState {
    pub(super) open: bool,
    /// Stop all asks in the head: "Stop 3 agents?".
    pub(super) asking: bool,
    /// The row the keys rest on; None: the head.
    pub(super) cursor: Option<usize>,
    /// When the line showed (ms): the rows that end after it stay listed until it leaves.
    pub(super) since: i64,
    /// The head under the pointer, and the row.
    pub(super) hover: bool,
    pub(super) hover_row: Option<usize>,
    /// When the head's words last changed (`motion::retitle`).
    pub(super) retitled: Option<Instant>,
    /// The opening's number, so each opening plays its rows' arrival once; when it last closed.
    pub(super) opening: usize,
    pub(super) closed_at: Option<Instant>,
    /// How many times Stop all has asked, so each question rises in once.
    pub(super) asked: usize,
}

impl Default for LineState {
    /// A line nobody has touched yet: closed, and no ended rows (none ended since it showed).
    fn default() -> Self {
        Self {
            open: false,
            asking: false,
            cursor: None,
            since: i64::MAX,
            hover: false,
            hover_row: None,
            retitled: None,
            opening: 0,
            closed_at: None,
            asked: 0,
        }
    }
}

impl CrewLine {
    pub(super) fn new(words: String, cx: &mut App) -> Self {
        Self {
            state: LineState {
                since: crate::code::now_ms(),
                ..LineState::default()
            },
            words,
            focus: cx.focus_handle(),
        }
    }
}

/// Whether the crew sync keeps a line for `crew`: the lead's turn ended while sub-agents or subsessions live.
pub(super) fn keeps_line(crew: &Crew) -> bool {
    model::live_count(crew) > 0 && crew.lead().status != AgentStatus::Running
}

/// What a key does to the line.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Act {
    /// It moved the cursor, or closed the question or the group.
    Moved,
    /// Open or close the group.
    Toggle,
    /// Open row `n` in Overview.
    Open(usize),
    /// Stop row `n`.
    Stop(usize),
    /// Not the line's key.
    Pass,
}

/// The keys on the line, with `rows` rows listed: Enter or Space on the head opens or closes it, ↑ and ↓ walk the rows,
/// Enter opens a row, ⌫ or Delete stops it, and Esc closes the question first, then the group.
pub(super) fn key(line: &mut LineState, key: &str, rows: usize) -> Act {
    key_on(&mut line.open, &mut line.asking, &mut line.cursor, key, rows)
}

fn key_on(open: &mut bool, asking: &mut bool, cursor: &mut Option<usize>, key: &str, rows: usize) -> Act {
    match key {
        "escape" if *asking => {
            *asking = false;
            Act::Moved
        }
        "escape" if *open => {
            *open = false;
            *cursor = None;
            Act::Moved
        }
        "enter" if *open && cursor.is_some_and(|at| at < rows) => Act::Open(cursor.unwrap()),
        "enter" | "space" if cursor.is_none() => Act::Toggle,
        "down" if *open && rows > 0 => {
            *cursor = Some(cursor.map_or(0, |at| (at + 1).min(rows - 1)));
            Act::Moved
        }
        "up" if *open && cursor.is_some() => {
            *cursor = cursor.and_then(|at| at.checked_sub(1));
            Act::Moved
        }
        "backspace" | "delete" if *open && cursor.is_some_and(|at| at < rows) => Act::Stop(cursor.unwrap()),
        _ => Act::Pass,
    }
}

/// Stop all's question: "Stop 1 agent?", "Stop 3 agents?".
pub(super) fn stop_question(live: usize) -> String {
    format!("Stop {live} agent{}?", if live == 1 { "" } else { "s" })
}

/// One row under the head: the canon's `AgentRow` for a sub-agent or subsession, and how to stop it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct LineRow {
    /// Its node in the agent tree.
    pub id: String,
    /// Its call id, else its node id: what its arc and its row's motion are keyed by.
    pub key: SharedString,
    pub row: AgentRow,
    pub stop: Stop,
}

/// How a row stops.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Stop {
    /// A sub-agent's task: `wb_task_stop`, as the Agents tab stops one.
    Task(String),
    /// A subsession: `runs.stop`.
    Session(String),
    /// It cannot be stopped from here (ended, or its agent takes no task controls).
    No,
}

/// The rows: the lead's direct sub-agents and subsessions, the live ones in the order they started, then the ones that
/// ended since the line showed (`since`, ms) in the order they ended.
pub(super) fn line_rows(crew: &Crew, since: i64, caps: Option<&AgentCapabilities>) -> Vec<LineRow> {
    let mut live = vec![];
    let mut ended = vec![];
    for node in crew.children_of(crew.lead()) {
        if !matches!(node.kind, AgentKind::Subagent | AgentKind::Linked) {
            continue;
        }
        if node.status.is_live() {
            live.push(node);
        } else if node.ended_at.is_some_and(|at| at >= since) {
            ended.push(node);
        }
    }
    ended.sort_by_key(|node| node.ended_at);
    live.into_iter()
        .chain(ended)
        .map(|node| {
            let key = node.call_id.clone().unwrap_or_else(|| node.id.clone());
            let input = json!({"description": node.name.clone().unwrap_or_else(|| node.title.clone()), "subagent_type": node.role});
            let stop = match node.kind {
                _ if !node.status.is_live() => Stop::No,
                AgentKind::Linked => node
                    .id
                    .strip_prefix("session:")
                    .map_or(Stop::No, |id| Stop::Session(id.to_string())),
                _ => match &node.task_id {
                    Some(task) if crew_fold::controls_of(node, caps).stop.available => Stop::Task(task.clone()),
                    _ => Stop::No,
                },
            };
            LineRow {
                id: node.id.clone(),
                key: key.clone().into(),
                row: AgentRow::of(&key, &input, Some(node)),
                stop,
            }
        })
        .collect()
}

/// How tall the open rows are: the rows shown, the foot, and the padding.
pub(super) fn rows_height(shown: usize) -> f32 {
    PAD_TOP + shown as f32 * ROW + FOOT + PAD_BOTTOM
}

/// A row arriving: it rises [`RISE`] px and fades in over `UI_LONG`, `delay` after the group opened.
pub(super) fn arrive_after<E: IntoElement + Styled + 'static>(
    element: E,
    id: ElementId,
    delay: Duration,
) -> impl IntoElement {
    let length = delay + motion::UI_LONG;
    element.with_animation(id, Animation::new(length), move |element, delta| {
        let into = length.as_secs_f32() * delta - delay.as_secs_f32();
        let t = motion::ease_out((into / motion::UI_LONG.as_secs_f32()).clamp(0., 1.));
        element.opacity(t).relative().top(px(RISE * (1. - t)))
    })
}

/// The group just closed: its rows fade over `UI_EXIT`, then a frame folds the height.
pub(super) fn closed(line: &mut LineState, cx: &mut Context<Workspace>) {
    line.closed_at = Some(Instant::now());
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(motion::UI_EXIT).await;
        if this.update(cx, |_, cx| cx.notify()).is_err() {
            log::debug!("the window closed before the crew line folded");
        }
    })
    .detach();
}

/// A ghost button in the head: 13 px, `text-2`, the hover fill under the pointer.
pub(super) fn ghost(id: &'static str, label: &'static str, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(24.))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(8.))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.text_2())
        .cursor_pointer()
        .hover(|style| style.bg(palette.hover).text_color(palette.foreground))
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::{Act, key_on, stop_question};

    struct Line {
        open: bool,
        asking: bool,
        cursor: Option<usize>,
    }

    impl Line {
        fn press(&mut self, key: &str, rows: usize) -> Act {
            key_on(&mut self.open, &mut self.asking, &mut self.cursor, key, rows)
        }
    }

    #[test]
    fn stop_all_asks_for_one_or_many() {
        assert_eq!(stop_question(1), "Stop 1 agent?");
        assert_eq!(stop_question(3), "Stop 3 agents?");
    }

    #[test]
    fn enter_or_space_on_the_head_toggles_the_group() {
        let mut line = Line {
            open: false,
            asking: false,
            cursor: None,
        };
        assert_eq!(line.press("enter", 3), Act::Toggle);
        assert_eq!(line.press("space", 3), Act::Toggle);
        // Closed, the arrows and Delete are not the line's.
        assert_eq!(line.press("down", 3), Act::Pass);
        assert_eq!(line.press("backspace", 3), Act::Pass);
        assert_eq!(line.press("escape", 3), Act::Pass);
    }

    #[test]
    fn the_arrows_walk_the_rows_and_enter_opens_one() {
        let mut line = Line {
            open: true,
            asking: false,
            cursor: None,
        };
        assert_eq!(line.press("down", 3), Act::Moved);
        assert_eq!(line.cursor, Some(0));
        line.press("down", 3);
        line.press("down", 3);
        line.press("down", 3);
        assert_eq!(line.cursor, Some(2), "the last row holds");
        assert_eq!(line.press("enter", 3), Act::Open(2));
        assert_eq!(line.press("backspace", 3), Act::Stop(2));
        assert_eq!(line.press("delete", 3), Act::Stop(2));
        line.press("up", 3);
        line.press("up", 3);
        line.press("up", 3);
        assert_eq!(line.cursor, None, "up from the first row is the head");
        assert_eq!(line.press("enter", 3), Act::Toggle);
    }

    #[test]
    fn escape_closes_the_question_then_the_group() {
        let mut line = Line {
            open: true,
            asking: true,
            cursor: Some(1),
        };
        assert_eq!(line.press("escape", 3), Act::Moved);
        assert!(!line.asking && line.open);
        assert_eq!(line.press("escape", 3), Act::Moved);
        assert!(!line.open);
        assert_eq!(line.cursor, None);
        assert_eq!(line.press("escape", 3), Act::Pass);
    }
}
