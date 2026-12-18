//! An open cloud session whose machine sleeps. Opening it, its tabs or a new terminal, and typing in its composer,
//! start no machine: its transcript shows from what Gateway kept, and only a sent message or Wake starts one
//! (`nexus_remote::activity::wakes` refuses the rest). So the screen says it sleeps where the machine is missing, with
//! Wake: a row over the composer, and a note in place of a tab that needs the machine.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_remote::machine::Status;

use super::code_view::CodeView;
use super::side_pane::Tool;
use super::{View, Workspace, glyph};
use crate::cloud::words::{self, StartLine};
use crate::i18n::tr;
use crate::machines::NOT_HERE;
use crate::pages::ui;
use crate::palette::Palette;

const ROW: &str = "Asleep · a message wakes it";
/// Why a terminal panel opens nothing.
pub(super) const NO_SHELL: &str = "The machine is asleep. Wake it to open a terminal.";

/// What tab `tool` says while the machine sleeps.
fn note(tool: Tool) -> &'static str {
    match tool {
        Tool::Changes => "The machine is asleep. Changes show once it wakes.",
        Tool::Files => "The machine is asleep. Files show once it wakes.",
        Tool::Browser => "The machine is asleep. The page shows once it wakes.",
        _ => "The machine is asleep. Commands show once it wakes.",
    }
}

/// Wake: the open session's machine starts now. A message held until the machine lists the session wakes it too
/// (`code_view.rs`).
pub(super) fn wake(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
    let View::Code(view) = &workspace.view else {
        return;
    };
    let Some(machine) = workspace.cloud_machine_of_session(&view.id).map(|m| m.id.clone()) else {
        return;
    };
    if let Err(error) = ask(&machine) {
        workspace.composer.pass_note(error, cx);
    }
    cx.notify();
}

fn ask(machine: &str) -> Result<(), String> {
    #[cfg(test)]
    if tests::asked(machine) {
        return Ok(());
    }
    crate::cloud::get().ok_or_else(|| NOT_HERE.to_string())?.wake(machine)
}

fn wake_button(id: &'static str, palette: Palette, cx: &mut Context<Workspace>) -> Stateful<Div> {
    ui::button(id, tr("Wake"), palette)
        .debug_selector(move || id.into())
        .on_click(cx.listener(|this, _, _, cx| wake(this, cx)))
}

/// The row over the composer of `view`, while its machine sleeps and nothing wakes it. The machine's own line
/// (`render_start_line`) takes its place when there is one.
pub(super) fn row(
    workspace: &Workspace,
    view: &CodeView,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    if !workspace.open_session_asleep() || workspace.machine_coming(view) || workspace.cloud_delivering(&view.id) {
        return None;
    }
    Some(
        h_flex()
            .debug_selector(|| "cloud-asleep-row".into())
            .w_full()
            .gap(px(8.))
            .pl(px(12.))
            .pr(px(6.))
            .py(px(6.))
            .rounded(px(crate::tokens::radius::CARD))
            .border_1()
            .border_color(palette.border)
            .bg(palette.raised)
            .text_size(px(13.))
            .text_color(palette.muted)
            .child(glyph(Lucide::Moon, palette.icon).size(px(14.)))
            .child(div().flex_1().min_w(px(0.)).truncate().child(tr(ROW)))
            .child(wake_button("cloud-wake", palette, cx))
            .into_any_element(),
    )
}

/// What stands in for tab `tool`'s content while the open session's machine sleeps; None when the tab has something to
/// show without it: a diff or a file read before, or a web page.
pub(super) fn tab(
    workspace: &Workspace,
    tool: Tool,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    if !workspace.open_session_asleep() || !workspace.side_needs_machine(tool, cx) {
        return None;
    }
    let View::Code(view) = &workspace.view else {
        return None;
    };
    // A wake on its way shows its step, as the line over the composer does.
    let line = workspace
        .coming_machine(view)
        .and_then(|machine| words::machine_line(&machine, crate::code::now_ms()));
    let (text, wakes) = match line {
        Some(StartLine::Busy(text)) => (text.into(), false),
        Some(StartLine::Failed(text)) => (text.into(), true),
        None => (tr(note(tool)), true),
    };
    Some(
        v_flex()
            .debug_selector(|| "cloud-asleep-tab".into())
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .px(px(32.))
            .pb(px(40.))
            .child(glyph(Lucide::Moon, palette.icon).size(px(16.)))
            .child(
                div()
                    .max_w(px(320.))
                    .text_center()
                    .text_size(px(13.))
                    .line_height(px(19.))
                    .text_color(palette.muted)
                    .child(text),
            )
            .when(wakes, |note| note.child(wake_button("cloud-wake-tab", palette, cx)))
            .into_any_element(),
    )
}

/// The machines changed: once the open session's machine answers after a sleep, its tabs read it again.
pub(super) fn follow(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
    let View::Code(view) = &workspace.view else {
        return;
    };
    let id = view.id.clone();
    let Some(machine) = workspace.cloud_machine_of_session(&id) else {
        return;
    };
    if words::is_asleep(&machine.info) {
        workspace.cloud_ui.slept = Some(id);
    } else if matches!(machine.status, Status::Connected { .. }) && workspace.cloud_ui.slept.as_ref() == Some(&id) {
        workspace.cloud_ui.slept = None;
        workspace.refresh_side(cx);
    }
}

#[cfg(test)]
#[path = "cloud_asleep_tests.rs"]
pub(super) mod tests;
