//! The set-up dialog minimized (`project_clone_here.rs`; design `pag_Lylhs3qxxqnE`, boards C2, C4 and C5): its
//! Gateway project's sidebar row carries a chip while the clones go on. Setting up turns the running session's arc,
//! and its tooltip says which repository clones and how many are in. Ready shows a check; Failed the red dot of the
//! setup chip (`projects_mode::status_slot`). A click brings the dialog back, or on Ready starts the waiting session.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::Workspace;
use super::glyph;
use super::project_clone_here::{CloneHere, Phase};
use crate::palette::Palette;

/// What the chip shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shown {
    SettingUp,
    Ready,
    Failed,
}

impl Shown {
    fn key(self) -> &'static str {
        match self {
            Shown::SettingUp => "setting-up",
            Shown::Ready => "ready",
            Shown::Failed => "failed",
        }
    }
}

impl CloneHere {
    /// What the chip of Gateway project row `row` shows: nothing unless its set-up dialog is minimized. A failed setup
    /// script does not fail the chip: the session starts all the same.
    pub(super) fn chip_of(workspace: &Workspace, row: &str, cx: &App) -> Option<Shown> {
        let here = workspace.groups.clone_here.as_ref()?;
        let dialog = here.dialog.read(cx);
        if dialog.minimized.is_none() || super::gateway_groups::gateway_id(row) != Some(dialog.project_id.as_str()) {
            return None;
        }
        Some(match dialog.phase() {
            Phase::Failed => Shown::Failed,
            _ if here.ready => Shown::Ready,
            _ => Shown::SettingUp,
        })
    }

    /// The chip, beside the row's setup chip.
    pub(super) fn chip(
        workspace: &Workspace,
        row: &str,
        palette: Palette,
        cx: &Context<Workspace>,
    ) -> Option<AnyElement> {
        let shown = CloneHere::chip_of(workspace, row, cx)?;
        let here = workspace.groups.clone_here.as_ref()?;
        let tip: SharedString = match shown {
            Shown::SettingUp => {
                let (now, done, total) = here.dialog.read(cx).progress();
                if total > 1 {
                    format!("{now} · {done} of {total}\nClick to open.").into()
                } else {
                    format!("{now}\nClick to open.").into()
                }
            }
            Shown::Ready if here.from_new_session => "Set up on this computer.\nClick to start your session.".into(),
            Shown::Ready => "Set up on this computer.".into(),
            Shown::Failed => "The set-up stopped.\nClick to see why.".into(),
        };
        let mark_id = format!("clone-here-chip-mark-{row}");
        let workspace_entity = cx.entity().downgrade();
        let chip = h_flex()
            .id(SharedString::from(format!("clone-here-chip-{row}")))
            .debug_selector(move || format!("clone-here-chip-{}", shown.key()))
            .flex_none()
            .h(px(20.))
            .px(px(6.))
            .gap(px(4.))
            .rounded(px(crate::tokens::radius::INLINE))
            .text_size(px(11.5))
            .text_color(palette.muted)
            .cursor_pointer()
            .hover(|style| style.bg(palette.selected))
            .map(|chip| match shown {
                Shown::SettingUp => chip.child(arc(&mark_id, palette)).child("Setting up"),
                // The check comes in over the arc (`UI_LONG`), as a running session's mark turns done.
                Shown::Ready => chip
                    .child(crate::motion::arrive(
                        div()
                            .flex_none()
                            .child(glyph(Lucide::Check, palette.foreground).size(px(12.))),
                        SharedString::from(format!("{mark_id}-ready")),
                        0.,
                    ))
                    .child("Ready"),
                Shown::Failed => chip
                    .bg(palette.status_failed.opacity(0.10))
                    .text_color(palette.foreground)
                    .child(div().flex_none().size(px(6.)).rounded(px(3.)).bg(palette.status_failed))
                    .child("Failed"),
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                let _ = workspace_entity.update(cx, |workspace, cx| CloneHere::chip_clicked(workspace, window, cx));
            })
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx));
        // It comes in as the dialog leaves (`UI`, eased out).
        Some(crate::motion::fade_in(chip, SharedString::from(format!("clone-here-chip-in-{row}"))).into_any_element())
    }
}

/// The running session's arc (`sidebar_marks`), as the Verifying chip turns it.
fn arc(id: &str, palette: Palette) -> AnyElement {
    use crate::code::Status;
    super::sidebar_marks::still(id, Status::Running, palette)
        .unwrap_or_else(|| super::sidebar_marks::moving(id, Status::Running, palette))
}
