//! A tool call's input as its open row shows it, shared by a session (`tool_body.rs`) and a side chat: the file it acts
//! on, its command, its edit as lines taken out and put in, the file it wrote, the plan's steps or its raw input. The
//! rules (`diff_rows`, `clip`) are `nexus_workbench::tool_rows`'s.

use std::ops::Range;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_models::code_blocks::ToolCall;
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::palette::Palette;
use nexus_workbench::tool_rows::{self, Sign};
use serde_json::Value;

/// What an added line reads in, as the Changes tool's count does.
pub const ADDED: u32 = 0x3a8f3e;

/// A string field of the call's input; empty when it has none.
pub fn text<'a>(input: &'a Value, key: &str) -> &'a str {
    input.get(key).and_then(Value::as_str).unwrap_or("")
}

/// Shared input details for a tool call in either the session or a sidechat.
pub fn tool_input(name: &str, call: &ToolCall, palette: Palette) -> AnyElement {
    tool_input_with(name, call, palette, &mut |_, rows| diff_lines(rows, palette))
}

/// A call's input, with each edit's diff (its index in the call, its rows) drawn by `diff`.
pub fn tool_input_with(
    name: &str,
    call: &ToolCall,
    palette: Palette,
    diff: &mut dyn FnMut(usize, Vec<(Sign, String)>) -> AnyElement,
) -> AnyElement {
    let mut diff = |index: usize, before: &str, after: &str| {
        let rows = tool_rows::diff_rows(before, after);
        (!rows.is_empty()).then(|| diff(index, rows))
    };
    let input = &call.input;
    let path = Some(text(input, "file_path"))
        .filter(|path| !path.is_empty())
        .or_else(|| Some(text(input, "notebook_path")).filter(|path| !path.is_empty()));
    let main: Option<AnyElement> = match name {
        "Bash" => Some(pre(format!("$ {}", text(input, "command")), palette).into_any_element()),
        "Edit" => diff(0, text(input, "old_string"), text(input, "new_string")),
        "MultiEdit" => {
            let edits = input
                .get("edits")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let diffs: Vec<_> = edits
                .iter()
                .enumerate()
                .filter_map(|(index, edit)| diff(index, text(edit, "old_string"), text(edit, "new_string")))
                .collect();
            (!diffs.is_empty()).then(|| v_flex().gap(px(4.)).children(diffs).into_any_element())
        }
        "Write" => Some(pre(tool_rows::clip(text(input, "content")), palette).into_any_element()),
        "TodoWrite" => {
            let todos = input
                .get("todos")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            Some(
                v_flex()
                    .gap(px(2.))
                    .text_size(px(12.5))
                    .children(todos.iter().map(|todo| {
                        let done = text(todo, "status") == "completed";
                        h_flex()
                            .gap(px(6.))
                            .text_color(if done { palette.faint } else { palette.muted })
                            .child(glyph(
                                if done { Lucide::SquareCheck } else { Lucide::Square },
                                palette.faint,
                            ))
                            .child(text(todo, "content").to_string())
                    }))
                    .into_any_element(),
            )
        }
        "ExitPlanMode" => Some(
            div()
                .text_size(px(12.5))
                .text_color(palette.muted)
                .child(text(input, "plan").to_string())
                .into_any_element(),
        ),
        "Read" | "Grep" | "Glob" | "LS" => None,
        _ => Some(pre(serde_json::to_string_pretty(input).unwrap_or_default(), palette).into_any_element()),
    };
    v_flex()
        .w_full()
        .gap(px(6.))
        .when_some(path, |column, path| column.child(pre(path.to_string(), palette)))
        .children(main)
        .into_any_element()
}

/// Preformatted text in the transcript's code box, as a failed call's error shows.
pub fn pre(text: String, palette: Palette) -> Div {
    pre_box(palette).child(text)
}

/// `pre`, with find's marks (`CodeView::find_marks_in`) painted on `text`.
pub fn pre_marked(text: String, marks: Vec<(Range<usize>, HighlightStyle)>, palette: Palette) -> Div {
    if marks.is_empty() {
        return pre(text, palette);
    }
    pre_box(palette).child(StyledText::new(text).with_highlights(marks))
}

fn pre_box(palette: Palette) -> Div {
    div()
        .w_full()
        .px(px(12.))
        .py(px(8.))
        .rounded(px(nexus_desktop_ui::tokens::radius::CONTROL))
        .bg(palette.raised)
        .font_family("Geist Mono")
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(palette.muted)
}

pub fn quiet(text: &'static str, palette: Palette) -> AnyElement {
    div()
        .text_size(px(12.))
        .text_color(palette.faint)
        .child(text)
        .into_any_element()
}

/// An edit as the lines it takes out and puts in (`Diff`).
pub fn diff_lines(rows: Vec<(Sign, String)>, palette: Palette) -> AnyElement {
    v_flex()
        .w_full()
        .px(px(12.))
        .py(px(8.))
        .rounded(px(nexus_desktop_ui::tokens::radius::CONTROL))
        .bg(palette.raised)
        .font_family("Geist Mono")
        .text_size(px(12.))
        .line_height(px(18.))
        .children(rows.into_iter().map(|(sign, line)| {
            let (mark, color) = match sign {
                Sign::Same => (" ", palette.muted),
                Sign::Removed => ("-", palette.destructive),
                Sign::Added => ("+", gpui_kit::rgb(ADDED).into()),
            };
            h_flex()
                .gap(px(8.))
                .text_color(color)
                .child(div().flex_none().w(px(8.)).child(mark))
                .child(
                    div()
                        .min_w(px(0.))
                        .child(if line.is_empty() { " ".to_string() } else { line }),
                )
        }))
        .into_any_element()
}
