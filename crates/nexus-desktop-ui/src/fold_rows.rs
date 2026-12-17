//! The rows of a Code session's folded work (`sessions::code_folds`): a card's header or a fold's row, "Show N
//! earlier steps", and a thought's row and text. Their owners add the clicks.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::work_folds;

use crate::buttons::disclosure;
use crate::palette::Palette;

/// A card's header or a fold's row: a static chevron (never a loader: only the now line spins) and one plain
/// sentence, which goes to the strongest ink under the pointer; then its facts. Its owner opens it.
#[allow(clippy::too_many_arguments)]
pub fn head_row(
    kind: &'static str,
    anchor: i64,
    label: &str,
    facts: Option<&str>,
    open: bool,
    depth: u8,
    palette: Palette,
) -> Stateful<Div> {
    let group: SharedString = format!("{kind}-head-{anchor}").into();
    h_flex()
        .id((kind, anchor as u64))
        .group(group.clone())
        .w_full()
        .min_h(px(28.))
        .pl(px(INDENT * depth as f32))
        .gap(px(8.))
        .text_size(px(14.))
        .cursor_pointer()
        .child(disclosure("chevron", open, palette.faint))
        .child(
            div()
                .flex_none()
                .text_color(palette.muted)
                .group_hover(group, |style| style.text_color(palette.foreground))
                .child(label.to_string()),
        )
        .when_some(facts.map(str::to_string), |row, facts| {
            row.child(
                div()
                    .flex_none()
                    .text_size(px(13.))
                    .text_color(palette.faint)
                    .child(facts),
            )
        })
}

/// "Show N earlier steps", in an open card.
pub fn earlier_row(kind: &'static str, key: i64, steps: usize, palette: Palette) -> Stateful<Div> {
    div()
        .id((kind, key as u64))
        .pl(px(INDENT))
        .py(px(4.))
        .text_size(px(13.))
        .text_color(palette.muted)
        .cursor_pointer()
        .hover(|style| style.text_color(palette.foreground))
        .child(work_folds::earlier_label(steps))
}

/// A thought's row (`ThinkingRow`): its chevron and "Thought for 14 s". Its owner opens it.
pub fn thought_head(kind: &'static str, key: u64, ms: Option<u64>, open: bool, palette: Palette) -> Stateful<Div> {
    let group: SharedString = format!("{kind}-{key}").into();
    h_flex()
        .id((kind, key))
        .group(group.clone())
        .w_full()
        .min_h(px(28.))
        .gap(px(8.))
        .text_size(px(14.))
        .cursor_pointer()
        .child(disclosure("chevron", open, palette.faint))
        .child(
            div()
                .text_color(palette.muted)
                .group_hover(group, |style| style.text_color(palette.foreground))
                .child(work_folds::thinking_label(ms)),
        )
}

/// An open thought's text, on the rail under its row.
pub fn thought_body(text: &str, palette: Palette) -> Div {
    thought_box(palette).child(text.to_string())
}

pub fn thought_box(palette: Palette) -> Div {
    div()
        .ml(px(7.))
        .pl(px(14.))
        .py(px(4.))
        .border_l_1()
        .border_color(palette.border)
        .text_size(px(13.))
        .line_height(px(20.))
        .text_color(palette.faint)
}

/// How far a row in an open card, or a fold in it, sits in.
pub const INDENT: f32 = 22.;

/// The icon a tool's row shows.
pub fn tool_icon(name: &str) -> Lucide {
    match name {
        "Bash" | "BashOutput" | "KillShell" => Lucide::SquareTerminal,
        "Read" | "NotebookRead" => Lucide::FileText,
        "Edit" | "MultiEdit" | "NotebookEdit" => Lucide::FilePenLine,
        "Write" => Lucide::FilePlus,
        "Grep" => Lucide::Search,
        "Glob" | "LS" => Lucide::FolderSearch,
        "WebFetch" | "WebSearch" => Lucide::Globe,
        "Task" | "Agent" => Lucide::Bot,
        "TodoWrite" => Lucide::ListTodo,
        "ExitPlanMode" => Lucide::Map,
        nexus_workbench::event::QUESTION_TOOL => Lucide::CircleQuestionMark,
        name if name.starts_with("mcp__computer_use__") || name.starts_with("mcp__computer-use__") => Lucide::Monitor,
        name if name.starts_with("mcp__") => Lucide::Plug,
        _ => Lucide::Wrench,
    }
}
