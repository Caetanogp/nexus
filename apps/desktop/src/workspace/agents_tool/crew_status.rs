//! The top bar's crew pill: what the session's sub-agents and background commands do, and a click to the Agents tab.
use super::super::glyph;
use super::super::side_pane::Tool;
use super::*;
use crate::palette::Palette;
use crate::ui::tooltip::Tip as _;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::*;

/// What the top bar's pill shows. None unless the session's sub-agents run, or background commands that the agent
/// waits on: once they end, the Agents tab keeps them and the bar lets the pill go. A command that is only kept running,
/// such as a dev server, shows no pill.
#[derive(Debug, PartialEq)]
pub(super) struct Pill {
    /// "2 agents running", or "3 tasks" once all have ended.
    label: String,
    /// Something still works: a spinner in place of the agent icon.
    running: bool,
    /// An agent needs you: the ring's hue.
    ring: Option<Hsla>,
}

pub(super) fn pill(crew: &Crew) -> Option<Pill> {
    let counts = &crew.counts;
    let running = counts.agents_running + counts.shells_running > 0;
    running.then(|| Pill {
        label: crew_fold::pill_label(counts),
        running,
        ring: model::waiting_hue(crew),
    })
}

/// The pill's count alone, for a tight bar: what still runs while something does, else every task.
fn short_count(counts: &nexus_workbench::crew_fold::CrewCounts) -> u64 {
    match counts.agents_running + counts.shells_running {
        0 => counts.total,
        running => running,
    }
}

impl Workspace {
    /// The top bar pill's words ("7 tasks") and its count alone ("7"), while the session has a crew.
    pub(in crate::workspace) fn crew_pill_words(&self) -> Option<(String, String)> {
        let crew = self.crew()?;
        let pill = pill(crew)?;
        Some((pill.label, short_count(&crew.counts).to_string()))
    }

    /// The top bar's pill: a spinner and "2 agents running" while they work, gone once they are done, and a
    /// ring in the waiting agent's hue while one needs you. It opens the side pane on the Agents tab. A tight bar
    /// shows the count alone (`words` false); the tooltip says what it counts.
    pub(in crate::workspace) fn render_crew_pill(
        &self,
        words: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let crew = self.crew()?;
        let mut pill = pill(crew)?;
        // The words need no tooltip. The count alone is a status without words: the tooltip says what it counts.
        let mut tip: Option<SharedString> = None;
        if !words {
            tip = Some(
                crate::key_bindings::with_hint(
                    &format!("{}: show them in the side pane", pill.label),
                    Tool::Agents.shortcut_id(),
                )
                .into(),
            );
            pill.label = short_count(&crew.counts).to_string();
        }
        let icon = if pill.running {
            Icon::new(Lucide::LoaderCircle)
                .size(px(12.))
                .text_color(palette.foreground)
                .with_animation(
                    "crew-pill-spinner",
                    Animation::new(Duration::from_millis(800))
                        .repeat()
                        .with_max_fps(crate::motion::LOOP_FPS),
                    |icon, delta| icon.transform(Transformation::rotate(percentage(delta))),
                )
                .into_any_element()
        } else {
            glyph(Lucide::Bot, palette.icon).size(px(13.)).into_any_element()
        };
        Some(
            h_flex()
                .id("code-crew-pill")
                .flex_none()
                .mr(px(4.))
                .h(px(22.))
                .px(px(8.))
                .gap(px(6.))
                .rounded_full()
                .bg(palette.hover)
                .when_some(pill.ring, |pill, hue| pill.border(px(1.5)).border_color(hue))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if pill.running {
                    palette.foreground
                } else {
                    palette.muted
                })
                .cursor_pointer()
                .hover(|style| style.bg(palette.selected).text_color(palette.foreground))
                .when_some(tip, |pill, tip| pill.tip_status(tip))
                .on_click(cx.listener(|this, _, window, cx| this.pick_tool(Tool::Agents, window, cx)))
                .child(icon)
                .child(pill.label)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::pill;
    use nexus_workbench::crew_fold::{CrewCounts, fold_crew};
    use nexus_workbench::event::SessionAgent;

    #[test]
    fn the_pill_counts_what_runs_and_goes_once_nothing_runs() {
        let mut crew = fold_crew(&[], SessionAgent::Claude);
        assert_eq!(pill(&crew), None);
        let label = |crew: &mut nexus_workbench::crew_fold::Crew, agents, shells, total| {
            crew.counts = CrewCounts {
                agents_running: agents,
                shells_running: shells,
                total,
                ..CrewCounts::default()
            };
            pill(crew).map(|pill| (pill.label, pill.running))
        };
        assert_eq!(label(&mut crew, 2, 0, 2), Some(("2 agents running".into(), true)));
        assert_eq!(
            label(&mut crew, 1, 1, 3),
            Some(("1 agent and 1 command running".into(), true))
        );
        assert_eq!(label(&mut crew, 0, 1, 1), Some(("1 command running".into(), true)));
        // Once all have ended, the bar lets the pill go: the Agents tab keeps them.
        assert_eq!(label(&mut crew, 0, 0, 3), None);
        assert_eq!(label(&mut crew, 0, 0, 1), None);
        // Only a dev server runs: nobody waits on it.
        crew.counts.kept_running = 1;
        assert_eq!(pill(&crew), None);
    }
}
