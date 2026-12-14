//! A session's crew in one line under the composer, as the Nexus app's `CrewLine` (`crew-controls.tsx`): the tree is
//! paused or hit the spend cap, the session was stopped, results go with the next message, and Stop while sessions
//! below it still work. The words and when they show are `nexus_workbench::crew_chips`, shared with the Nexus app's
//! `crew-chips.ts`.
//!
//! Stop shows whether or not the parent runs (`crew_chips::crew_stop`). While it runs nothing, Stop is the person's
//! Stop on it, which reaches every session below. While its turn runs, Stop stops only the subsessions, each with the
//! ones it started, and leaves the parent's turn alone: the composer's own Stop ends that.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::crew_chips::{CrewStop, Crews, Session, crew_chips, crew_stop, running_text};

mod group;
pub(super) use group::mark_view;

use super::Workspace;
use super::code_dock::action_button;
use crate::palette::Palette;

const STOP_TIP: &str = "Stop every session this one started, and the ones they started. Only you can start them again.";
/// Stop's tooltip while the parent's own turn runs.
const STOP_SUBSESSIONS_TIP: &str = "Stop the subsessions this session started, and the ones they started. This \
                                    session's turn keeps going: use its own Stop for that. Only you can start them again.";

/// Stop's tooltip for `stop`.
fn stop_tip(stop: CrewStop) -> &'static str {
    match stop {
        CrewStop::Tree => STOP_TIP,
        CrewStop::Subsessions => STOP_SUBSESSIONS_TIP,
    }
}

impl Workspace {
    /// Whether session `id`'s machine sends the crew's controls: a server whose core says so, or this computer's runner.
    fn crew_controls_offered(&self, id: &str) -> bool {
        let machine = self.session_by_id(id).and_then(|session| session.machine.clone());
        match machine {
            Some(machine) => crate::machines::get().has_feature(&machine, nexus_workbench::orchestra::CONTROLS_FEATURE),
            None => self.runner.is_some(),
        }
    }

    /// The line for session `id`; None when there is nothing to say, or its machine's core is older.
    pub(super) fn render_crew_line(&self, id: &str, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let session = self.session_by_id(id)?;
        let sessions = self
            .projects
            .iter()
            .flat_map(|project| &project.sessions)
            .chain(&self.code_list.archived);
        let crews = Crews::new(sessions.map(|session| Session {
            id: &session.id,
            parent: session.parent.as_deref(),
            title: &session.title,
            facts: &session.crew,
        }));
        let chips = crew_chips(&session.crew, &crews.place(&session.id));
        let running = crews.running(&session.id);
        let stop = crew_stop(&session.crew, running);
        // While the parent's turn runs, Stop reaches each child that works, and the sessions below it.
        let targets: Vec<String> = match stop {
            Some(CrewStop::Tree) => vec![session.id.clone()],
            Some(CrewStop::Subsessions) => crews
                .working_children(&session.id)
                .into_iter()
                .map(str::to_string)
                .collect(),
            None => Vec::new(),
        };
        let stop = stop.filter(|_| !targets.is_empty());
        if (chips.is_empty() && stop.is_none()) || !self.crew_controls_offered(id) {
            return None;
        }
        let chip = |text: String| {
            div()
                .flex_none()
                .px(px(8.))
                .py(px(2.))
                .rounded(px(6.))
                .bg(palette.selected)
                .text_color(palette.foreground)
                .child(text)
        };
        let thread = session.id.clone();
        let stop_button = stop.map(|stop| {
            let tip = stop_tip(stop);
            action_button("crew-stop", Some(Lucide::Square), "Stop", false, palette)
                .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(runs) = this.runs(&thread) {
                        for target in &targets {
                            runs.stop(target.clone());
                        }
                    }
                    cx.notify();
                }))
        });
        let stop = stop.is_some();
        Some(
            h_flex()
                .id("crew-line")
                .w_full()
                .gap(px(8.))
                .justify_between()
                .px(px(4.))
                .text_size(px(12.5))
                .text_color(palette.muted)
                .child(
                    h_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .flex_wrap()
                        .gap(px(6.))
                        .children(chips.into_iter().map(|one| chip(one.text)))
                        .when(stop, |line| line.child(div().child(running_text(running)))),
                )
                .children(stop_button)
                .into_any_element(),
        )
    }
}
