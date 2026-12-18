//! Transcript rows that hold no state: a sub-agent's row, a failed tool call and a session that could not start.
//! They take their clicks as closures. The app's `workspace/code_view.rs` draws them.

use std::ops::Range;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_composer::tool_rows::{ASK_TO_FIX, tool_row};
use nexus_desktop_composer::transcript_lines::output_box;
use nexus_desktop_models::subagent_rows::AgentRow;
use nexus_desktop_ui::buttons::{disclosure, glyph};
use nexus_desktop_ui::dock_pieces::action_button;
use nexus_desktop_ui::palette::Palette;
use nexus_workbench::crew_fold::AgentStatus;

/// A click a row hands back to the window.
pub trait Click: Fn(&ClickEvent, &mut Window, &mut App) + 'static {}
impl<F: Fn(&ClickEvent, &mut Window, &mut App) + 'static> Click for F {}

/// A sub-agent's row (`tool-view.tsx`'s `AgentRow`): how it stands, what it does, its type or what it does now,
/// and its steps. `mark` is its state's shape. `inspect` is Open's click. `toggle` opens it to what it did, or folds
/// it to this one line. It has no tooltip: a prompt covers the screen, and Open shows it.
pub fn agent_row(
    row: &AgentRow,
    open: bool,
    mark: AnyElement,
    palette: Palette,
    inspect: impl Click,
    toggle: impl Click,
) -> Stateful<Div> {
    let title = row
        .title
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("Sub-agent")
        .to_string();
    let row_id: SharedString = format!("agent-{}", row.call_id).into();
    let inspect_id: SharedString = format!("inspect-agent-{}", row.call_id).into();
    let title_id: SharedString = format!("agent-title-{}", row.call_id).into();
    let word = |color: Hsla, text: SharedString| div().flex_none().whitespace_nowrap().text_color(color).child(text);
    h_flex()
        .id(row_id)
        .w_full()
        .min_h(px(28.))
        .px(px(8.))
        .mx(px(-8.))
        .gap(px(8.))
        .rounded(px(8.))
        .text_size(px(13.))
        .cursor_pointer()
        .hover(|style| style.bg(palette.hover))
        .child(if row.policy.is_some() {
            glyph(Lucide::ShieldOff, palette.faint).into_any_element()
        } else {
            mark
        })
        .when(row.policy.is_some(), |line| {
            line.child(word(palette.faint, "Blocked".into()))
        })
        .child(
            div()
                .min_w(px(0.))
                .truncate()
                .text_color(palette.foreground)
                .child(nexus_desktop_ui::tooltip::truncated(title_id, title)),
        )
        .when(row.status == AgentStatus::Needs, |line| {
            line.child(word(palette.foreground, row.state_word().into()))
        })
        .when(row.status == AgentStatus::Stopped, |line| {
            line.child(word(palette.faint, row.state_word().into()))
        })
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_color(palette.faint)
                .child(row.aside().unwrap_or_default().to_string()),
        )
        .when_some(row.meta(), |line, meta| line.child(word(palette.faint, meta.into())))
        .when(row.status == AgentStatus::Failed && row.policy.is_none(), |line| {
            line.child(word(palette.status_failed, row.state_word().into()))
        })
        .child(
            div()
                .id(inspect_id)
                .flex_none()
                .whitespace_nowrap()
                .px(px(8.))
                .py(px(4.))
                .rounded(px(8.))
                .text_color(palette.muted)
                .cursor_pointer()
                .hover(|s| s.bg(palette.selected))
                .child("Open")
                .on_click(inspect),
        )
        .child(disclosure("disclosure", open, palette.faint))
        .on_click(toggle)
}

/// What a failed tool call shows. `marks` are Find's matches in `error`.
pub struct FailedTool<'a> {
    pub ix: usize,
    pub call_id: &'a str,
    pub name: &'a str,
    pub summary: &'a str,
    pub error: &'a str,
    pub open: bool,
    pub marks: Vec<(Range<usize>, HighlightStyle)>,
    /// A refused cloud start: "Couldn't start" in the failed tone in place of "Failed" (board W2 of the cloud
    /// subsessions design page).
    pub couldnt_start: bool,
}

/// A tool call that failed: a red ✕ in place of its icon, its words as any call's, and "Failed" after them in the
/// row's tone (red is only the ✕, TR-W8). A click (`toggle`) opens the error under the row (`tool-row.tsx` expands a
/// call to its output), with the canon's ways on: Ask the agent to fix it (`fix`, when shown), and Copy error (TR-M4).
pub fn failed_tool(tool: FailedTool<'_>, palette: Palette, toggle: impl Click, fix: Option<impl Click>) -> AnyElement {
    let FailedTool {
        ix,
        call_id,
        name,
        summary,
        error,
        open,
        marks,
        couldnt_start,
    } = tool;
    let (word, tone) = if couldnt_start {
        (crate::subsession_card::rules::COULDNT_START, palette.destructive)
    } else {
        ("Failed", palette.muted)
    };
    let row = tool_row(
        ("tool", ix),
        glyph(Lucide::CircleX, palette.status_failed),
        name,
        summary,
        false,
        palette,
    )
    .child(div().flex_none().text_size(px(13.)).text_color(tone).child(word));
    let area = SharedString::from(format!("tool-error-{call_id}"));
    // With no error text there is nothing to open: no chevron, no pointer.
    let row = if error.is_empty() {
        row.into_any_element()
    } else {
        row.cursor_pointer()
            .child(disclosure("disclosure", open, palette.faint))
            .on_click(toggle)
            .into_any_element()
    };
    let shown = open && !error.is_empty();
    let body = shown.then(|| {
        let copy = error.to_string();
        v_flex()
            .w_full()
            .pt(px(4.))
            .gap(px(4.))
            .child(output_box(palette).child(StyledText::new(error.to_string()).with_highlights(marks)))
            .child(
                h_flex()
                    .gap(px(6.))
                    .when_some(fix, |row, fix| {
                        row.child(
                            action_button(("fix-step", ix), None, ASK_TO_FIX, false, palette)
                                .border_1()
                                .border_color(palette.border)
                                .on_click(fix),
                        )
                    })
                    .child(
                        action_button(("copy-error", ix), None, "Copy error", false, palette)
                            .on_click(move |_, _, cx| nexus_desktop_ui::clipboard::write(copy.clone(), cx)),
                    ),
            )
            .into_any_element()
    });
    // The error unfolds and folds over `COLLAPSE`, as the chevron turns (`motion/reveal.rs`).
    v_flex()
        .w_full()
        .child(row)
        .child(nexus_desktop_ui::motion::reveal(area, shown, body))
        .into_any_element()
}

/// A session that could not start: why, with Copy, then Try again (`retry`) and Edit (`edit`).
pub fn start_failed(error: SharedString, palette: Palette, retry: impl Click, edit: impl Click) -> Div {
    let action = |id: &'static str, label: &'static str| {
        div()
            .id(id)
            .px(px(10.))
            .py(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(palette.border)
            .text_size(px(13.))
            .text_color(palette.foreground)
            .cursor_pointer()
            .hover(|style| style.bg(palette.hover))
            .child(label)
    };
    v_flex()
        .gap(px(10.))
        .px(px(14.))
        .py(px(12.))
        .rounded(px(12.))
        .border_1()
        .border_color(palette.border)
        .child(
            h_flex()
                .gap(px(8.))
                .text_sm()
                .text_color(palette.destructive)
                .child(glyph(Lucide::CircleAlert, palette.destructive))
                .child(div().flex_1().min_w(px(0.)).child(error.clone()))
                .child(nexus_desktop_ui::code_block::copy_button(error, palette)),
        )
        .child(
            h_flex()
                .gap(px(8.))
                .child(action("start-retry", "Try again").on_click(retry))
                .child(action("start-edit", "Edit").on_click(edit)),
        )
}
