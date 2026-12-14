//! Which device controls the open session: "Controlled from iPhone · 2 min ago" beside its title, while this computer
//! ran a command from another of the person's devices there in the last ten minutes (`Workbench::controlled_from`).
//! The workbench records each verified sender; this asks it when the session changes, and again while the line shows,
//! so its time moves and it goes once it is old. The top bar draws it and `probe_controlled_from` (`code_title.rs`) asks;
//! the window keeps it with its other Code session state (`code_session.rs`).

use std::time::{Duration, Instant};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::session_sync::control::ControlledFrom;

use super::runs::Runs;
use super::{Workspace, glyph};
use crate::palette::Palette;

/// How long an answer stands before the open session asks again, unless the session changed first.
const ASK_EVERY: Duration = Duration::from_secs(20);
/// A session that changes as its agent works asks at most this often.
const ASK_GAP: Duration = Duration::from_secs(1);

/// The open session's last answer.
#[derive(Default)]
pub(super) struct ControlledFromState {
    /// The session last asked about and its `updated_at` then, and when it was asked.
    asked: Option<(String, i64, Instant)>,
    answer: Option<ControlledFrom>,
    _ask: Option<Task<()>>,
    /// A draw due once a change within [`ASK_GAP`] may be asked about.
    later: Option<Task<()>>,
}

impl ControlledFromState {
    /// The line for session `id` at `now`, from the last answer about it.
    pub(super) fn line(&self, id: &str, now: i64) -> Option<String> {
        let (asked, _, _) = self.asked.as_ref()?;
        if asked != id {
            return None;
        }
        self.answer.as_ref()?.line(now)
    }

    /// The session last asked about and its `updated_at` then.
    #[cfg(test)]
    pub(super) fn asked_about(&self) -> Option<(&str, i64)> {
        self.asked.as_ref().map(|(id, at, _)| (id.as_str(), *at))
    }

    /// How long until `id` at `updated` is asked about again: zero for now, None while the last answer stands.
    fn wait(&self, id: &str, updated: i64) -> Option<Duration> {
        let Some((asked, at, when)) = &self.asked else {
            return Some(Duration::ZERO);
        };
        let elapsed = when.elapsed();
        if asked != id || elapsed >= ASK_EVERY {
            Some(Duration::ZERO)
        } else if *at != updated {
            Some(ASK_GAP.saturating_sub(elapsed))
        } else {
            None
        }
    }

    /// Whether session `id` at `updated` is asked about now: when it changed or the last answer is old. A change a
    /// moment after the last ask probes again once the gap passed, so that change is asked about too.
    pub(super) fn due(&mut self, id: &str, updated: i64, cx: &mut Context<Workspace>) -> bool {
        match self.wait(id, updated) {
            None => false,
            Some(wait) if !wait.is_zero() => {
                if self.later.is_none() {
                    self.later = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(wait).await;
                        let _ = this.update(cx, |this, cx| {
                            state(this).later = None;
                            this.probe_controlled_from(cx);
                        });
                    }));
                }
                false
            }
            Some(_) => true,
        }
    }

    /// Asks this computer's workbench, through `runs`, who controlled session `id` at `updated`.
    pub(super) fn ask(&mut self, id: String, updated: i64, runs: Runs, cx: &mut Context<Workspace>) {
        if self.asked.as_ref().is_some_and(|(asked, _, _)| *asked != id) {
            self.answer = None;
        }
        self.asked = Some((id.clone(), updated, Instant::now()));
        let answer = runs.call("wb_control_recent", serde_json::json!({ "threadId": id }));
        self._ask = Some(cx.spawn(async move |this, cx| {
            let answer: Option<ControlledFrom> = answer
                .await
                .ok()
                .and_then(Result::ok)
                .and_then(|value| serde_json::from_value(value).ok())
                .flatten();
            let shown = answer.is_some();
            let _ = this.update(cx, |this, cx| {
                let current = state(this);
                if current.asked.as_ref().is_some_and(|(asked, _, _)| *asked == id) && current.answer != answer {
                    current.answer = answer;
                    cx.notify();
                }
            });
            // While it shows, ask again once the answer is old, and draw so the time moves.
            if shown {
                cx.background_executor().timer(ASK_EVERY).await;
                let _ = this.update(cx, |this, cx| {
                    this.probe_controlled_from(cx);
                    cx.notify();
                });
            }
        }));
    }
}

/// Where the window keeps this state: with the other Code session state (`code_session.rs`).
fn state(workspace: &mut Workspace) -> &mut ControlledFromState {
    &mut workspace.code_state.controlled_from
}

/// The quiet tag beside the title: a phone's icon and the line.
pub(super) fn controlled_from_tag(line: String, palette: Palette) -> Div {
    h_flex()
        .flex_none()
        .gap(px(4.))
        .debug_selector(|| "title-controlled-from".into())
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(palette.faint)
        .child(glyph(Lucide::Smartphone, palette.faint).size(px(12.)))
        .child(div().max_w(px(260.)).truncate().child(line))
}

#[cfg(test)]
#[path = "controlled_from_probe_tests.rs"]
mod probe_tests;

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` brings GPUI's own `test` attribute: the standard one is meant here.
    use core::prelude::v1::test;

    fn answered(id: &str, at: i64) -> ControlledFromState {
        ControlledFromState {
            asked: Some((id.into(), 0, Instant::now())),
            answer: Some(ControlledFrom {
                device_id: "dev_phone".into(),
                name: Some("iPhone".into()),
                at,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn the_open_session_says_which_phone_controlled_it_lately() {
        let at = 1_000_000_000;
        let state = answered("session-a", at);
        assert_eq!(
            state.line("session-a", at + 2 * 60_000).as_deref(),
            Some("Controlled from iPhone · 2 min ago")
        );
        assert_eq!(state.line("session-b", at), None, "an answer about another session");
        assert_eq!(
            state.line("session-a", at + 10 * 60_000),
            None,
            "ten minutes on it goes"
        );
        assert_eq!(
            ControlledFromState::default().line("session-a", at),
            None,
            "not asked yet"
        );
    }

    #[test]
    fn asks_again_when_the_session_changes_or_the_answer_is_old() {
        let asked_at = |ago: Duration| ControlledFromState {
            asked: Some(("session-a".into(), 0, Instant::now() - ago)),
            ..Default::default()
        };
        let now = Some(Duration::ZERO);
        let fresh = answered("session-a", 0);
        assert_eq!(fresh.wait("session-a", 0), None, "the answer stands");
        assert!(
            fresh
                .wait("session-a", 1)
                .is_some_and(|wait| !wait.is_zero() && wait <= ASK_GAP),
            "the session changed a moment after it asked: once the gap passed"
        );
        assert_eq!(
            asked_at(ASK_GAP).wait("session-a", 1),
            now,
            "the session changed: a command may have run"
        );
        assert_eq!(fresh.wait("session-b", 0), now, "another session");
        assert_eq!(ControlledFromState::default().wait("session-a", 0), now);
        assert_eq!(asked_at(ASK_EVERY).wait("session-a", 0), now, "an old answer");
    }
}
