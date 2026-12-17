//! How Local mode's clones look (design `pag_efI7bKnKBTc3`, L-CLONING and L-CLONE-FAILED): each repository's chip
//! marks its clone (waiting, running with git's percentage, cloned, failed), a failed one says why under the chips, and
//! the footer says the step, then offers Retry and "Open project" after a failure. The model is `new_project_clone.rs`.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::new_project::NewProjectDialog;
use super::new_project_view::line;
use super::project_dialog::view::project_button;
use super::status_glyph;
use crate::models::local_clone::{CloneState, LocalClones};
use crate::palette::Palette;

/// A clone's mark on its chip.
pub(super) fn clone_look(state: &CloneState, palette: Palette) -> (Lucide, Hsla) {
    match state {
        CloneState::Waiting => (Lucide::Circle, palette.faint),
        CloneState::Running { .. } => (Lucide::LoaderCircle, palette.muted),
        CloneState::Done => (Lucide::Check, palette.status_running),
        CloneState::Failed(_) => (Lucide::X, palette.status_failed),
    }
}

/// A chip's text: the repository, and git's percentage while it clones.
pub(super) fn clone_text(full_name: &str, state: Option<&CloneState>) -> SharedString {
    match state {
        Some(CloneState::Running {
            percent: Some(percent), ..
        }) => format!("{full_name} · {percent}%").into(),
        _ => full_name.to_string().into(),
    }
}

impl NewProjectDialog {
    /// Why each failed clone failed, under the chips.
    pub(super) fn render_clone_failures(&self, palette: Palette) -> Vec<AnyElement> {
        let Some(clones) = &self.clones else {
            return Vec::new();
        };
        clones
            .repos
            .iter()
            .filter_map(|repo| match &repo.state {
                CloneState::Failed(why) => {
                    let selector = format!("new-project-clone-failed-{}", repo.key);
                    Some(
                        line(
                            SharedString::from(selector.clone()),
                            Lucide::X,
                            palette.status_failed,
                            format!("{}: {why}", repo.full_name),
                            palette,
                        )
                        .debug_selector(move || selector.clone())
                        .into_any_element(),
                    )
                }
                _ => None,
            })
            .collect()
    }

    /// The footer once the clones started: the step while they run; after a failure, what failed with "Open project"
    /// and Retry.
    pub(super) fn render_clone_footer(&self, clones: &LocalClones, palette: Palette, cx: &Context<Self>) -> AnyElement {
        let busy = clones.busy();
        let failed = clones.failed();
        let (icon, note): (Lucide, SharedString) = if busy {
            let step = clones.step().unwrap_or_else(|| "Cloning…".into());
            (Lucide::LoaderCircle, step.into())
        } else {
            let some = if failed == 1 {
                "1 repository".to_string()
            } else {
                format!("{failed} repositories")
            };
            (
                Lucide::X,
                format!("{some} couldn't be cloned. Retry, or open the project without them.").into(),
            )
        };
        let buttons = if busy {
            h_flex()
                .child(project_button("new-project-cancel", "Cancel", false, false, palette))
                .child(project_button("new-project-cloning", "Cloning…", true, false, palette))
        } else {
            let retry: &'static str = match failed {
                1 => "Retry 1",
                2 => "Retry 2",
                3 => "Retry 3",
                _ => "Retry",
            };
            h_flex()
                .child(
                    project_button("new-project-cancel", "Cancel", false, true, palette)
                        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                )
                .child(
                    project_button("new-project-clone-open", "Open project", false, true, palette)
                        .on_click(cx.listener(|this, _, _, cx| this.open_cloned(cx))),
                )
                .child(
                    project_button("new-project-clone-retry", retry, true, true, palette)
                        .on_click(cx.listener(|this, _, _, cx| this.retry_clones(cx))),
                )
        };
        v_flex()
            .px(px(24.))
            .py(px(16.))
            .gap(px(12.))
            .border_t_1()
            .border_color(palette.border)
            .child(
                h_flex()
                    .id("new-project-note")
                    .debug_selector(|| "new-project-note".into())
                    .gap(px(8.))
                    .items_start()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(palette.faint)
                    .child(
                        div()
                            .pt(px(2.5))
                            .child(status_glyph("mark", icon, palette.icon, px(12.))),
                    )
                    .child(div().flex_1().min_w(px(0.)).child(note)),
            )
            .child(buttons.justify_end().gap(px(8.)))
            .into_any_element()
    }
}
