//! A watched command's exit notice, drawn as a step row and not as the sentence the agent reads. The workbench sends
//! the agent "The watched command … exited with code 0. Read its output with terminal_read." when a command it ran
//! with `watch` ends (`nexus_workbench::terminal::watch`). The person sees the command's row: the terminal icon, what
//! happened, the command in mono, and its exit code at the right edge. A click opens the command in the Workbench's
//! Commands list.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::terminal::{WatchEnd, WatchNotice};

use super::code_view::step_row;
use super::{Workspace, glyph};
use crate::palette::Palette;

/// What a watched command's row says.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Words {
    /// The step's words, after its icon.
    pub verb: &'static str,
    /// The command, as the agent saw it named, or its id when it had no name.
    pub command: String,
    /// "exit 0" at the right edge; none when the command was stopped or gave no code.
    pub code: Option<String>,
    /// It exited with a code other than 0: a failed step's ✕ takes the icon's place.
    pub failed: bool,
}

pub(super) fn words(notice: &WatchNotice) -> Words {
    let (verb, code, failed) = match notice.end {
        WatchEnd::Exited(0) => ("Command finished", Some(0), false),
        WatchEnd::Exited(code) => ("Command failed", Some(code), true),
        WatchEnd::Stopped => ("Command stopped", None, false),
        WatchEnd::NoCode => ("Command ended", None, false),
    };
    Words {
        verb,
        command: if notice.name.is_empty() {
            notice.id.clone()
        } else {
            notice.name.clone()
        },
        code: code.map(|code| format!("exit {code}")),
        failed,
    }
}

/// Under the row of a notice the agent could not take.
const NOT_TOLD: &str = "The agent was not told. Send a message to tell it.";

pub(super) fn not_told(palette: Palette) -> Div {
    div()
        .pl(px(22.))
        .text_size(px(12.))
        .text_color(palette.muted)
        .child(NOT_TOLD)
}

impl Workspace {
    /// A watched command's row: as any step's, with its hover fill; a click opens the command when it can.
    pub(super) fn render_watched(
        &self,
        ix: usize,
        notice: &WatchNotice,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let said = words(notice);
        let icon = if said.failed {
            glyph(Lucide::CircleX, palette.status_failed)
        } else {
            glyph(Lucide::SquareTerminal, palette.faint)
        };
        let opens = self.command_opens(&notice.id, cx);
        let verb = div().text_color(palette.muted).child(said.verb).into_any_element();
        let row = step_row(("watched", ix), icon, verb, &said.command, palette).when_some(said.code, |row, code| {
            // A fact at the right edge, as a fold's "6 steps" is: 13, faint.
            row.child(
                div()
                    .flex_none()
                    .text_size(px(13.))
                    .text_color(palette.faint)
                    .child(code),
            )
        });
        let row = row.debug_selector(move || format!("watched-row-{ix}"));
        let row = if opens {
            let id = notice.id.clone();
            row.cursor_pointer()
                .tooltip(|window, cx| Tooltip::new("Show in Commands").build(window, cx))
                .on_click(cx.listener(move |this, _, window, cx| this.open_command(id.clone(), window, cx)))
                .into_any_element()
        } else {
            row.into_any_element()
        };
        v_flex()
            .w_full()
            .child(row)
            .when(!notice.delivered, |column| column.child(not_told(palette)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use nexus_workbench::terminal::{WatchEnd, WatchNotice, watch_notice};

    use super::{Words, words};

    fn notice(name: &str, end: WatchEnd) -> WatchNotice {
        WatchNotice {
            id: "0c3697d0".into(),
            name: name.into(),
            end,
            delivered: true,
        }
    }

    #[test]
    fn the_row_says_what_happened_to_the_command() {
        let read = watch_notice(
            "The watched command \"cd /tmp/apps-merge && (bash restack.sh ruyvieira\" (0c3697d0-4e65-48d6-9de5-5c4cdf94100a) \
             exited with code 0. Read its output with terminal_read.",
        )
        .expect("the notice in the report");
        assert_eq!(
            words(&read),
            Words {
                verb: "Command finished",
                command: "cd /tmp/apps-merge && (bash restack.sh ruyvieira".into(),
                code: Some("exit 0".into()),
                failed: false,
            }
        );
        let failed = words(&notice("cargo test", WatchEnd::Exited(101)));
        assert_eq!(
            (failed.verb, failed.code.as_deref(), failed.failed),
            ("Command failed", Some("exit 101"), true)
        );
        let stopped = words(&notice("npm run dev", WatchEnd::Stopped));
        assert_eq!(
            (stopped.verb, stopped.code, stopped.failed),
            ("Command stopped", None, false)
        );
        let ended = words(&notice("make", WatchEnd::NoCode));
        assert_eq!((ended.verb, ended.code), ("Command ended", None));
        assert_eq!(
            words(&notice("", WatchEnd::Exited(0))).command,
            "0c3697d0",
            "no name: its id"
        );
    }
}
