//! Two reminders Nexus writes for the agent, drawn as step rows and not as the sentences it reads: the commands it left
//! running when its turn ended (`nexus_workbench::terminal::leftover_notice`), and a watched command that printed
//! nothing for a while (`silent_notice`).
//!
//! The row's words say what happened, so they stay true. Its right end says how the command is doing now: "Running 4m",
//! "Stopping…", "Stopped", "exit 0". It says nothing once the session's command list no longer knows. Under the pointer
//! a running command's age gives its place to Stop. A click opens the command in the Workbench's Commands list. Several
//! commands fold into one row.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::terminal::{LeftoverCommand, LeftoverNotice, SilentNotice};

use super::code_folds::INDENT;
use super::code_view::step_row;
use super::{View, Workspace, glyph, watched_row};
use crate::palette::Palette;
use crate::side::shared_terminals::{CommandNow, CommandState, row_button};
use crate::ui::buttons::focusable;
use crate::ui::fold_rows::head_row;
use crate::ui::motion;

/// The room the right end keeps, so the command does not move when its state changes.
const END: f32 = 84.;

/// What a row's right end says, and whether it says the command failed. A command that still stops says it itself.
fn end(state: &CommandState) -> (String, bool) {
    match state {
        CommandState::Running { age: Some(age) } if age != "now" => (format!("Running {age}"), false),
        CommandState::Running { .. } => ("Running".into(), false),
        CommandState::Stopping { .. } => ("Stopping…".into(), false),
        CommandState::Stopped => ("Stopped".into(), false),
        CommandState::Exited(code) => (format!("exit {code}"), *code != 0),
        CommandState::Ended => ("Ended".into(), false),
    }
}

/// A fold's facts: how many of its commands still run. None once none does.
fn still_running(states: &[Option<CommandNow>]) -> Option<String> {
    let running = states
        .iter()
        .flatten()
        .filter(|now| matches!(now.state, CommandState::Running { .. } | CommandState::Stopping { .. }))
        .count();
    (running > 0).then(|| format!("{running} running"))
}

/// One command's row: its place in the transcript and in its fold, and what is known of it.
struct Line<'a> {
    ix: usize,
    nth: usize,
    /// None inside a fold, whose head already says it.
    verb: Option<String>,
    id: &'a str,
    name: &'a str,
    /// The sub-agent that started it; empty when its name is not known.
    subagent: Option<&'a str>,
}

/// The pointer and the keyboard on one row: either shows its Stop.
struct Reach {
    hovered: bool,
    focus: FocusHandle,
}

/// The reminder of the commands the agent left running.
pub(super) fn left_running(
    workspace: &Workspace,
    ix: usize,
    notice: &LeftoverNotice,
    open: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let line = |nth: usize, command: &LeftoverCommand, verb: Option<String>, window: &mut Window, cx: &mut _| {
        let line = Line {
            ix,
            nth,
            verb,
            id: &command.id,
            name: &command.name,
            subagent: command.subagent.as_deref(),
        };
        command_row(workspace, line, palette, window, cx)
    };
    if let ([command], 0) = (notice.commands.as_slice(), notice.more) {
        return line(0, command, Some("Left running".into()), window, cx);
    }
    let states: Vec<_> = notice
        .commands
        .iter()
        .map(|command| workspace.command_now(&command.id, cx))
        .collect();
    let count = notice.commands.len() + notice.more;
    let key = notice.key().to_string();
    let head = head_row(
        "left-running-fold",
        ix as i64,
        &format!("{count} commands left running"),
        still_running(&states).as_deref(),
        open,
        0,
        palette,
    )
    .debug_selector(move || format!("left-running-fold-{ix}"))
    .on_click(cx.listener(move |this, _, _, cx| {
        if let View::Code(view) = &mut this.view {
            if !view.open_leftovers.remove(&key) {
                view.open_leftovers.insert(key.clone());
            }
            view.list.remeasure_items(ix..ix + 1);
            cx.notify();
        }
    }));
    // The notice only counts the rest, so their line opens the list at a command it names.
    let listed = notice
        .commands
        .iter()
        .find(|command| workspace.command_opens(&command.id, cx))
        .map(|command| command.id.clone());
    let rows: Vec<_> = notice
        .commands
        .iter()
        .enumerate()
        .map(|(nth, command)| line(nth, command, None, window, cx))
        .collect();
    let body = v_flex()
        .w_full()
        .pl(px(INDENT))
        .children(rows)
        .when(notice.more > 0, |body| {
            body.child(
                div()
                    .id(("left-running-more", ix))
                    .py(px(4.))
                    .text_size(px(13.))
                    .text_color(palette.faint)
                    .child(format!("{} more in Commands", notice.more))
                    .when_some(listed, |more, id| {
                        more.cursor_pointer()
                            .hover(|more| more.text_color(palette.foreground))
                            .on_click(cx.listener(move |this, _, window, cx| this.open_command(id.clone(), window, cx)))
                    }),
            )
        });
    v_flex()
        .w_full()
        .child(head)
        .child(motion::reveal(
            ("left-running-body", ix),
            open,
            Some(body.into_any_element()),
        ))
        .into_any_element()
}

/// The reminder of a watched command that printed nothing for a while.
pub(super) fn silent(
    workspace: &Workspace,
    ix: usize,
    notice: &SilentNotice,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let line = Line {
        ix,
        nth: 0,
        verb: Some(format!("No output for {} min", notice.minutes)),
        id: &notice.id,
        name: &notice.name,
        subagent: None,
    };
    v_flex()
        .w_full()
        .child(command_row(workspace, line, palette, window, cx))
        .when(!notice.delivered, |column| column.child(watched_row::not_told(palette)))
        .into_any_element()
}

fn command_row(
    workspace: &Workspace,
    line: Line<'_>,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let Line { ix, nth, id, .. } = line;
    let now = workspace.command_now(id, cx);
    let failed = now.as_ref().is_some_and(|now| end(&now.state).1);
    let icon = if failed {
        glyph(Lucide::CircleX, palette.status_failed)
    } else {
        glyph(Lucide::SquareTerminal, palette.faint)
    };
    let verb = line
        .verb
        .map(|verb| div().text_color(palette.muted).child(verb).into_any_element());
    // The list has the whole command; the reminder only its first characters.
    let title = match &now {
        Some(now) => now.title.as_str(),
        None if line.name.is_empty() => id,
        None => line.name,
    };
    let key = format!("{ix}-{id}");
    let reach = window.use_keyed_state(SharedString::from(format!("left-running-{key}")), cx, |_, cx| Reach {
        hovered: false,
        focus: cx.focus_handle(),
    });
    let shows_stop = now.as_ref().is_some_and(|now| now.stops)
        && (reach.read(cx).hovered || reach.read(cx).focus.is_focused(window));
    let row = step_row(("left-running", ix), icon, verb, title, palette)
        .debug_selector(move || format!("left-running-{ix}-{nth}"))
        .when_some(line.subagent, |row, subagent| {
            row.child(
                div()
                    .flex_none()
                    .max_w(relative(0.3))
                    .truncate()
                    .text_size(px(13.))
                    .text_color(palette.faint)
                    .child(match subagent {
                        "" => "from a sub-agent".to_string(),
                        title => format!("from {title}"),
                    }),
            )
        })
        .when_some(now, |row, now| {
            let focus = reach.read(cx).focus.clone();
            row.child(right_end(&key, id, now, shows_stop, focus, palette, cx))
        })
        .on_hover({
            let reach = reach.clone();
            move |hovered, _, cx| {
                reach.update(cx, |reach, cx| {
                    reach.hovered = *hovered;
                    cx.notify();
                })
            }
        });
    let row = if workspace.command_opens(id, cx) {
        let id = id.to_string();
        row.cursor_pointer()
            .tooltip(|window, cx| Tooltip::new("Show in Commands").build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| this.open_command(id.clone(), window, cx)))
            .into_any_element()
    } else {
        row.into_any_element()
    };
    // Each row of a fold has its own ids.
    div()
        .id(("left-running-row", nth))
        .w_full()
        .child(row)
        .into_any_element()
}

/// The row's right end: the state, and over it Stop while the row is pointed at or Stop has the keyboard.
fn right_end(
    key: &str,
    id: &str,
    now: CommandNow,
    shows_stop: bool,
    focus: FocusHandle,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let (text, failed) = end(&now.state);
    let word = div()
        .text_size(px(13.))
        .text_color(if failed { palette.destructive } else { palette.faint });
    let word = match now.state {
        CommandState::Stopping { shimmers: true } => word
            .child(motion::shimmer(
                format!("left-running-stopping-{key}"),
                text,
                palette.muted,
                palette.foreground,
            ))
            .into_any_element(),
        // Its age ticks in place; only a change of state moves.
        CommandState::Running { .. } => word.child(text).into_any_element(),
        _ => motion::retitle(word.child(text.clone()), &text, now.since),
    };
    let slot = div()
        .relative()
        .flex_none()
        .min_w(px(END))
        .flex()
        .items_center()
        .justify_end()
        .child(motion::fade_to(
            div().child(word),
            SharedString::from(format!("left-running-state-{key}")),
            if shows_stop { 0. } else { 1. },
        ));
    if !now.stops {
        return slot.into_any_element();
    }
    let id = id.to_string();
    let stop = focusable(
        row_button(&id, "left-running-stop", "Stop", false, true, palette),
        palette,
    )
    .track_focus(&focus)
    .bg(palette.selected)
    .on_click(cx.listener(move |this, _, _, cx| {
        // The row under it opens the command; this only stops it.
        cx.stop_propagation();
        this.stop_command(&id, cx);
    }));
    slot.child(
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .flex()
            .items_center()
            .child(motion::fade_to(
                div().child(stop),
                SharedString::from(format!("left-running-stop-{key}")),
                if shows_stop { 1. } else { 0. },
            )),
    )
    .into_any_element()
}

#[cfg(test)]
#[path = "leftover_row_tests.rs"]
mod tests;
