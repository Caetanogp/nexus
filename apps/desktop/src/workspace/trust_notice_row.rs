//! The session notice for a project nobody trusted yet (`nexus_workbench::claude_trust::trust_notice`), drawn with its
//! answer: Trust project and Keep off, in the session, instead of a pointer to the sidebar's project menu. The answer is
//! the menu's (`save_project_trust`), so it is the same per project, and it applies from the agent's next start: the
//! next message.
//!
//! Before the project's answer is read, the card offers both choices. Once the person answers, it says what happens now.
//!
//! The card's state lives on the trust state (`Asks`); the session view calls it and saves the answer
//! (`claude_trust.rs`).

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::event::TrustAgent;

use super::claude_trust::Asks;
use super::glyph;
use crate::i18n::tr;
use crate::palette::Palette;
use nexus_desktop_ui::card_buttons::answer_button;

/// What the card shows for the project's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Answer {
    /// Never answered, or not read yet: both choices.
    Open,
    /// The answer is being saved.
    Saving,
    Trusted,
    KeptOff,
}

/// The card's state from the project's last read answer (`trusted`) and whether a save is under way.
pub(super) fn answer(trusted: Option<bool>, saving: bool) -> Answer {
    match (saving, trusted) {
        (true, _) => Answer::Saving,
        (false, Some(true)) => Answer::Trusted,
        (false, Some(false)) => Answer::KeptOff,
        (false, None) => Answer::Open,
    }
}

impl Asks {
    /// The card's state for the notice about `project`.
    pub(super) fn notice_answer(&self, project: Option<&str>) -> Answer {
        answer(
            project
                .and_then(|id| self.read.get(id))
                .and_then(|answer| answer.trusted),
            project.is_some_and(|id| self.saving.contains(id)),
        )
    }

    /// Whether the notice still has to ask for `project`'s answer: not read yet, and not asked before.
    pub(super) fn notice_wants_read(&self, project: &str) -> bool {
        !self.read.contains_key(project) && !self.notice_reads.contains(project)
    }

    /// Marks `project`'s answer as asked for by a notice. False when it was read or asked already: each project is
    /// read once.
    pub(super) fn take_notice_read(&mut self, project: &str) -> bool {
        self.notice_wants_read(project) && self.notice_reads.insert(project.to_string())
    }
}

/// The notice card `ix` for `agent`'s notice in state `state`, for a project whose settings would turn on `found`.
/// `on_answer` gets Trust project (true) or Keep off (false); the buttons work only while the card is `Answer::Open`
/// and `answerable` (the session has a project).
pub(super) fn render(
    ix: usize,
    agent: TrustAgent,
    found: &str,
    state: Answer,
    answerable: bool,
    palette: Palette,
    on_answer: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let agent = agent.name();
    let (icon, title) = match state {
        Answer::Trusted => (
            Lucide::ShieldCheck,
            tr("Trusted. {agent} loads this project's own settings from your next message.").replace("{agent}", agent),
        ),
        Answer::KeptOff => (
            Lucide::Shield,
            tr("Kept off. You can change this from the project's menu in the sidebar.").to_string(),
        ),
        Answer::Open | Answer::Saving => (
            Lucide::Shield,
            tr("{agent} uses only your own settings here").replace("{agent}", agent),
        ),
    };
    let head = h_flex()
        .gap(px(8.))
        .items_center()
        .child(glyph(icon, palette.faint))
        .child(div().text_size(px(13.)).text_color(palette.foreground).child(title));
    let open = matches!(state, Answer::Open | Answer::Saving);
    let on_answer = Rc::new(on_answer);
    v_flex()
        .id(("trust-notice", ix))
        .debug_selector(move || format!("trust-notice-{ix}"))
        .w_full()
        .gap(px(8.))
        .py(px(6.))
        .child(head)
        .when(open, |card| {
            let enabled = state == Answer::Open && answerable;
            let (trust, keep_off) = (on_answer.clone(), on_answer);
            card.child(
                div().pl(px(22.)).text_size(px(12.)).text_color(palette.muted).child(
                    tr("This project has its own {found}. Trust it only if you trust what its repository contains.")
                        .replace("{found}", found),
                ),
            )
            .child(
                h_flex()
                    .pl(px(22.))
                    .gap(px(8.))
                    .child(
                        answer_button(("trust-notice-trust", ix), tr("Trust project"), true, enabled, palette)
                            .debug_selector(move || format!("trust-notice-trust-{ix}"))
                            .when(enabled, |button| {
                                button.on_click(move |_, window, cx| trust(true, window, cx))
                            }),
                    )
                    .child(
                        answer_button(("trust-notice-off", ix), tr("Keep off"), false, enabled, palette)
                            .when(enabled, |button| {
                                button.on_click(move |_, window, cx| keep_off(false, window, cx))
                            }),
                    ),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{Answer, answer};

    #[test]
    fn the_card_follows_the_projects_answer() {
        assert_eq!(answer(None, false), Answer::Open);
        assert_eq!(answer(Some(true), false), Answer::Trusted);
        assert_eq!(answer(Some(false), false), Answer::KeptOff);
        assert_eq!(
            answer(None, true),
            Answer::Saving,
            "a save under way offers no second answer"
        );
        assert_eq!(answer(Some(false), true), Answer::Saving);
    }
}

#[cfg(test)]
#[path = "trust_notice_row_tests.rs"]
mod view_tests;
