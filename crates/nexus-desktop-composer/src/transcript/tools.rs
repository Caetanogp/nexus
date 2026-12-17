//! A tool call's row, as the session's: what it did, and once open what it took and gave back.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_sessions::code::ToolCall;
use nexus_desktop_ui::buttons::{disclosure, glyph};
use nexus_desktop_ui::palette::Palette;
use nexus_workbench::tool_rows;

use super::TranscriptHost;
use super::rows::toggle;
use crate::tool_input;
use crate::tool_rows::{tool_mark, tool_row};

/// A call that failed: it opens to what it said, when it said something.
#[allow(clippy::too_many_arguments)]
pub(super) fn failed<H: TranscriptHost>(
    host: &H,
    ix: usize,
    name: &str,
    summary: &str,
    id: &str,
    error: &str,
    palette: Palette,
    cx: &mut Context<H>,
) -> AnyElement {
    let ids = H::IDS;
    let open = host.state().open.contains(id);
    let row = tool_row(
        (ids.tool, ix),
        glyph(Lucide::CircleX, palette.destructive),
        name,
        summary,
        false,
        palette,
    )
    .debug_selector(move || format!("{}-{ix}", ids.tool))
    .child(
        div()
            .flex_none()
            .text_size(px(13.))
            .text_color(palette.destructive)
            .child("Failed"),
    );
    let id = id.to_string();
    let row = if error.is_empty() {
        row
    } else {
        row.cursor_pointer()
            .child(disclosure("disclosure", open, palette.faint))
            .on_click(cx.listener(move |this, _, _, cx| toggle(this, &id, cx)))
    };
    v_flex()
        .w_full()
        .gap(px(4.))
        .child(row)
        .when(open && !error.is_empty(), |column| {
            column.child(
                div()
                    .w_full()
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .bg(palette.raised)
                    .font_family("Geist Mono")
                    .text_size(px(11.5))
                    .line_height(px(18.))
                    .text_color(palette.muted)
                    .child(error.to_string()),
            )
        })
        .into_any_element()
}

pub(super) fn tool<H: TranscriptHost>(
    host: &H,
    ix: usize,
    name: &str,
    summary: &str,
    call: &ToolCall,
    palette: Palette,
    cx: &mut Context<H>,
) -> AnyElement {
    let ids = H::IDS;
    let id = call.id.clone();
    let open = host.state().open.contains(&id);
    let running = call.output.is_none() && host.running(ix);
    let group: SharedString = format!("{}-row-{ix}", ids.tool).into();
    let row = tool_row(
        (ids.tool, ix),
        tool_mark(name, palette),
        name,
        summary,
        running,
        palette,
    )
    .debug_selector(move || format!("{}-{ix}", ids.tool))
    .group(group.clone())
    .cursor_pointer()
    .child(
        div()
            .flex_none()
            .when(!open, |slot| {
                slot.opacity(0.).group_hover(group.clone(), |style| style.opacity(1.))
            })
            .child(disclosure("disclosure", open, palette.faint)),
    )
    .on_click(cx.listener(move |this, _, _, cx| toggle(this, &id, cx)));
    v_flex()
        .w_full()
        .gap(px(4.))
        .child(row)
        .when(open, |row| row.child(output(host, ix, name, call, palette, cx)))
        .into_any_element()
}

fn output<H: TranscriptHost>(
    host: &H,
    ix: usize,
    name: &str,
    call: &ToolCall,
    palette: Palette,
    cx: &mut Context<H>,
) -> AnyElement {
    let ids = H::IDS;
    let all = host.state().all_output.contains(&call.id);
    let mut body = v_flex()
        .w_full()
        .pl(px(22.))
        .gap(px(6.))
        .child(tool_input::tool_input(name, call, palette));
    if let Some(output) = &call.output {
        let preview = tool_rows::preview_output(&output.text);
        let shown = if all || preview.more == 0 {
            output.text.clone()
        } else {
            format!(
                "{}\n{}\n{}",
                preview.head,
                tool_rows::more_lines_label(preview.more),
                preview.tail
            )
        };
        body = body.child(tool_input::pre(shown, palette));
        if !all && preview.more > 0 {
            let id = call.id.clone();
            body = body.child(
                div()
                    .id((ids.output_all, ix))
                    .debug_selector(move || format!("{}-{ix}", ids.output_all))
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .cursor_pointer()
                    .child(tool_rows::show_all_label(preview.total))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state_mut().all_output.insert(id.clone());
                        cx.notify();
                    })),
            );
        }
        if output.truncated {
            body = body.child(note("Cut at 64 KiB.", palette));
        }
    } else {
        body = body.child(note("No result yet.", palette));
    }
    body.into_any_element()
}

fn note(line: &'static str, palette: Palette) -> Div {
    div().text_size(px(12.)).text_color(palette.faint).child(line)
}
