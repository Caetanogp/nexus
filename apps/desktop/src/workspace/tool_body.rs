//! A tool call's row opens to what it did, as the Nexus app's does (`ToolBody` and `OutputPreview` in Nexus UI's
//! `work-run.tsx`): the file it acts on, then its command, its edit as lines taken out and put in, the file it wrote,
//! the plan's steps or its input, then its output cut to four lines with "Show all N lines". A command the agent
//! waits for has "Move to background" (`tool-view.tsx`'s `MoveToBackground`, `wb_task_background`). The rules
//! (`preview_output`, `diff_rows`, `clip`) are `nexus_workbench::tool_rows`'s.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::tool_rows::{self, Sign};
use serde_json::{Value, json};

use super::code_find::Part;
use super::code_view::tool_row;
use super::diff_fold;
use super::find_reveal::drawn_output;
use super::{View, Workspace, glyph};
use crate::code::ToolCall;
use crate::palette::Palette;
pub(super) use nexus_desktop_composer::tool_input::{ADDED, diff_lines, pre_marked, quiet, text, tool_input_with};

/// Whether a running call is a command the agent can stop waiting for: a Bash call not already in the background.
pub(super) fn can_background(name: &str, call: &ToolCall) -> bool {
    name == "Bash"
        && call.output.is_none()
        && call.input.get("run_in_background").and_then(Value::as_bool) != Some(true)
}

/// The file a call acts on and the line to open it at, for Mod-click (the Nexus app's `FILE_KINDS`, `filePathOf` and
/// `lineOf`): a Read, Write or Edit names its file, and a Read opens at its offset. None for any other call.
pub(super) fn editor_target(name: &str, input: &Value) -> Option<(String, Option<u32>)> {
    if !matches!(name, "Read" | "Write" | "Edit" | "MultiEdit" | "NotebookEdit") {
        return None;
    }
    let path = [text(input, "file_path"), text(input, "notebook_path")]
        .into_iter()
        .find(|path| !path.is_empty())?;
    let line = (name == "Read")
        .then(|| input.get("offset").and_then(Value::as_u64))
        .flatten()
        .filter(|offset| *offset > 0)
        .and_then(|offset| u32::try_from(offset).ok());
    Some((path.to_string(), line))
}

/// The lines an edit takes out and puts in, as the row's "+3 −1" says them; None for calls that edit nothing.
fn edit_counts(name: &str, call: &ToolCall) -> Option<(usize, usize)> {
    let (before, after) = match name {
        "Edit" => (text(&call.input, "old_string"), text(&call.input, "new_string")),
        "Write" => ("", text(&call.input, "content")),
        _ => return None,
    };
    let rows = tool_rows::diff_rows(before, after);
    let added = rows.iter().filter(|(sign, _)| matches!(sign, Sign::Added)).count();
    let removed = rows.iter().filter(|(sign, _)| matches!(sign, Sign::Removed)).count();
    (added + removed > 0).then_some((added, removed))
}

impl Workspace {
    /// A call's row (not a failed one): click opens it to what it did; a command it waits for offers the background.
    pub(super) fn render_tool(
        &self,
        ix: usize,
        name: &str,
        summary: &str,
        call: &ToolCall,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let View::Code(view) = &self.view else {
            return div().into_any_element();
        };
        if let Some(handed) = call.output.as_ref().and_then(|output| output.handoff.as_ref()) {
            return self.render_handoff(ix, handed, palette, cx);
        }
        // A subsession it started: its card, not the call's row.
        if let Some(child) = call.output.as_ref().and_then(|output| output.subsession.as_ref()) {
            return super::subsession_card::render(self, ix, child, palette, cx);
        }
        let open = view.open_tools.contains(&call.id);
        let hovered = view.hovered_tool.as_ref() == Some(&call.id);
        let running = self.code_running();
        let background =
            can_background(name, call) && running && self.code_session().is_some_and(|session| session.background);
        let moving = view.moving.contains(&call.id);
        let failed = view
            .row_error
            .as_ref()
            .filter(|(id, _)| *id == call.id)
            .map(|(_, error)| error.clone());
        let call_id = call.id.clone();
        let hover_id = call.id.clone();
        let target = editor_target(name, &call.input);
        let counts = edit_counts(name, call);
        let row = tool_row(
            ("tool", ix),
            super::code_view::tool_mark(name, palette),
            name,
            summary,
            running && call.output.is_none(),
            palette,
        )
        .debug_selector(move || format!("tool-row-{ix}"))
        .cursor_pointer()
        .when_some(counts, |row, (added, removed)| {
            row.child(
                h_flex()
                    .flex_none()
                    .gap(px(4.))
                    .text_size(px(13.))
                    .when(added > 0, |counts| {
                        counts.child(div().text_color(gpui_kit::rgb(ADDED)).child(format!("+{added}")))
                    })
                    .when(removed > 0, |counts| {
                        counts.child(
                            div()
                                .text_color(palette.destructive)
                                .child(format!("\u{2212}{removed}")),
                        )
                    }),
            )
        })
        // The row opens to what it did: the chevron fades in under the pointer over `HOVER`, as the fill does, and
        // stays while open.
        .child(crate::motion::fade_to(
            div()
                .flex_none()
                .child(super::disclosure("disclosure", open, palette.faint)),
            "chevron",
            if open || hovered { 1. } else { 0. },
        ))
        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
            if let View::Code(view) = &mut this.view {
                let was = view.hovered_tool.as_ref() == Some(&hover_id);
                if *hovered && !was {
                    view.hovered_tool = Some(hover_id.clone());
                } else if !*hovered && was {
                    view.hovered_tool = None;
                } else {
                    return;
                }
                cx.notify();
            }
        }))
        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
            // Cmd-click (Ctrl off a Mac) on a file's row opens the file in the person's editor, as in the Nexus app.
            if event.modifiers().secondary(cx)
                && let Some((path, line)) = target.clone()
            {
                let call = call_id.clone();
                this.emit_code_view(super::code_view::CodeViewEvent::OpenFile { call, path, line }, cx);
                return;
            }
            if let View::Code(view) = &mut this.view {
                if !view.open_tools.remove(&call_id) {
                    view.open_tools.insert(call_id.clone());
                }
                view.list.remeasure_items(ix..ix + 1);
                cx.notify();
            }
        }));
        let id = call.id.clone();
        // Each part under the row brings its own 4px above it, so a closed body takes no room.
        let body = open.then(|| {
            div()
                .pt(px(4.))
                .child(self.tool_body(ix, name, call, view.all_output.contains(&call.id), palette, cx))
                .into_any_element()
        });
        v_flex()
            .w_full()
            .child(row)
            .when(background, |column| {
                column.child(
                    h_flex().pt(px(4.)).pl(px(22.)).child(
                        h_flex()
                            .id(("move-background", ix))
                            .h(px(24.))
                            .px(px(8.))
                            .gap(px(4.))
                            .rounded(px(6.))
                            .bg(palette.hover)
                            .text_size(px(12.))
                            .text_color(if moving { palette.faint } else { palette.muted })
                            .child(glyph(Lucide::ArrowDownToLine, palette.icon))
                            .when(!moving, |button| {
                                button
                                    .cursor_pointer()
                                    .hover(|style| style.bg(palette.hover))
                                    .on_click(cx.listener(move |this, _, _, cx| this.move_to_background(id.clone(), cx)))
                            })
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(
                                    "Stop waiting for this command: the agent goes on, and the command runs on in the background",
                                )
                                .build(window, cx)
                            })
                            .child("Move to background"),
                    ),
                )
            })
            .when_some(failed, |column, error| {
                column.child(
                    div()
                        .pt(px(4.))
                        .pl(px(28.))
                        .text_size(px(12.))
                        .text_color(palette.destructive)
                        .child(error),
                )
            })
            // The body unfolds and folds over `COLLAPSE`, as the chevron turns (`motion/reveal.rs`).
            .child(crate::motion::reveal(
                SharedString::from(format!("tool-body-{}", call.id)),
                open,
                body,
            ))
            .into_any_element()
    }

    /// Tell the agent to stop waiting for command `id` (`wb_task_background`); it runs on as a background task.
    fn move_to_background(&mut self, id: String, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else {
            return;
        };
        let thread = view.id.clone();
        if !view.moving.insert(id.clone()) {
            return;
        }
        view.row_error = None;
        let Some(runs) = self.runs(&thread) else {
            return;
        };
        let read = runs.call("wb_task_background", json!({ "threadId": thread, "toolUseId": id }));
        cx.spawn(async move |this, cx| {
            let answer = read
                .await
                .unwrap_or_else(|_| Err("The command's answer was lost.".into()));
            let _ = this.update(cx, |this, cx| {
                if let View::Code(view) = &mut this.view
                    && view.id == thread
                {
                    view.moving.remove(&id);
                    let error = match answer {
                        Ok(value) if value == Value::Bool(false) || value["backgrounded"] == false => {
                            Some("The agent did not move it to the background.".to_string())
                        }
                        Ok(_) => None,
                        Err(error) => Some(error),
                    };
                    view.row_error = error.map(|error| (id, error));
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Open `path` in the saved editor at `line`, in the session's folder (the Nexus app's `useOpenFile`). A session on
    /// another machine has no folder here; the reason shows under call `id`'s row.
    pub(super) fn open_tool_file(&mut self, id: String, path: String, line: Option<u32>, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else {
            return;
        };
        view.row_error = None;
        let thread = view.id.clone();
        // The Files preview's folder (`side_pane.rs`'s `scope_folder`): it also reads a session the local background
        // service runs. A server's session has no folder here.
        let folder = if crate::machines::get().machine_of(&thread).is_some() {
            Err("Open in editor is available for sessions on this computer.".to_string())
        } else {
            self.code
                .as_ref()
                .ok_or_else(|| "Code is not ready.".to_string())
                .and_then(|code| code.folder(&thread))
                .map(|folder| folder.path)
        };
        let open = cx.background_executor().spawn(async move {
            let folder = folder?;
            crate::editor_choice::open_file(&folder, &path, line)
        });
        cx.spawn(async move |this, cx| {
            let result = open.await;
            let _ = this.update(cx, |this, cx| {
                if let View::Code(view) = &mut this.view
                    && view.id == thread
                {
                    view.row_error = result.err().map(|error| (id, error));
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// What an opened call shows (`ToolBody`).
    fn tool_body(
        &self,
        ix: usize,
        name: &str,
        call: &ToolCall,
        all: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let output: AnyElement = match &call.output {
            None => quiet("No result yet.", palette),
            Some(output) if output.text.trim().is_empty() => div().into_any_element(),
            Some(output) => {
                let preview = tool_rows::preview_output(&output.text);
                // Find's marks, where the lines it shows draw them.
                let marks = match &self.view {
                    View::Code(view) => view.find_marks_in(ix, Part::ToolOutput, &output.text),
                    _ => Vec::new(),
                };
                let (shown, marks) = drawn_output(&output.text, all, marks);
                v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(palette.faint)
                            .child(if output.error { "Error" } else { "Output" }),
                    )
                    .child(
                        pre_marked(shown, marks, palette)
                            .when(output.error, |box_| box_.text_color(palette.destructive)),
                    )
                    .when(!all && preview.more > 0, |column| {
                        let call_id = call.id.clone();
                        column.child(
                            div()
                                .id(("show-all", ix))
                                .text_size(px(12.5))
                                .text_color(palette.muted)
                                .cursor_pointer()
                                .hover(|style| style.text_color(palette.foreground))
                                .child(tool_rows::show_all_label(preview.total))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let View::Code(view) = &mut this.view {
                                        view.all_output.insert(call_id.clone());
                                        view.list.remeasure_items(ix..ix + 1);
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .when(output.truncated, |column| {
                        column.child(quiet("Cut at 64 KiB.", palette))
                    })
                    .into_any_element()
            }
        };
        // A diff above the limit folds (`diff_fold.rs`); "Show diff" and "Hide diff" keep their state per diff.
        let shown = match &self.view {
            View::Code(view) => Some(&view.shown_diffs),
            _ => None,
        };
        let path = text(&call.input, "file_path").to_string();
        let input = tool_input_with(name, call, palette, &mut |index, rows| {
            let (added, removed) = diff_fold::changed_lines(&rows);
            if !diff_fold::foldable(added, removed) {
                return diff_lines(rows, palette);
            }
            let key = diff_fold::fold_key(&call.id, index);
            let open = shown.is_some_and(|shown| shown.contains(&key));
            let header = fold_header(ix, &key, &path, (added, removed), open, palette, cx);
            v_flex()
                .w_full()
                .gap(px(4.))
                .child(header)
                .when(open, |column| column.child(diff_lines(rows, palette)))
                .into_any_element()
        });
        v_flex()
            .w_full()
            .pl(px(28.))
            .gap(px(6.))
            .child(input)
            .child(output)
            .into_any_element()
    }
}

/// A folded diff's row: its file, "+N −M lines", "Show diff" (or "Hide diff" once open) and "Open in Changes", which
/// shows the file in the Changes tool as following the agent's edits does, and leaves the fold as it is.
fn fold_header(
    ix: usize,
    key: &str,
    path: &str,
    (added, removed): (usize, usize),
    open: bool,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let name = std::path::Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string());
    let button = |id: String, label: &'static str| {
        h_flex()
            .id(SharedString::from(id))
            .flex_none()
            .h(px(24.))
            .px(px(8.))
            .rounded(px(6.))
            .bg(palette.hover)
            .text_size(px(12.))
            .text_color(palette.muted)
            .cursor_pointer()
            .hover(|style| style.text_color(palette.foreground))
            .child(label)
    };
    let toggle_key = key.to_string();
    let action = if open {
        diff_fold::FoldAction::HideDiff
    } else {
        diff_fold::FoldAction::ShowDiff
    };
    let toggle = button(format!("diff-fold-{key}"), if open { "Hide diff" } else { "Show diff" }).on_click(
        cx.listener(move |this, _: &ClickEvent, _, cx| {
            if let View::Code(view) = &mut this.view {
                diff_fold::apply(&mut view.shown_diffs, &toggle_key, action);
                view.list.remeasure_items(ix..ix + 1);
                cx.notify();
            }
        }),
    );
    let changes = (!path.is_empty()).then(|| {
        let path = path.to_string();
        button(format!("diff-changes-{key}"), "Open in Changes").on_click(cx.listener(
            move |this, _: &ClickEvent, window, cx| {
                let target = super::side_pane::navigation::Target::Changes(path.clone());
                this.show_workbench_target(target, false, window, cx);
            },
        ))
    });
    h_flex()
        .w_full()
        .px(px(12.))
        .py(px(6.))
        .gap(px(8.))
        .rounded(px(crate::tokens::radius::CONTROL))
        .bg(palette.raised)
        .text_size(px(12.5))
        .child(
            div()
                .min_w(px(0.))
                .text_color(palette.foreground)
                .font_family("Geist Mono")
                .child(name),
        )
        .child(
            h_flex()
                .flex_none()
                .gap(px(4.))
                .child(div().text_color(gpui_kit::rgb(ADDED)).child(format!("+{added}")))
                .child(
                    div()
                        .text_color(palette.destructive)
                        .child(format!("\u{2212}{removed}")),
                )
                .child(
                    div()
                        .text_color(palette.faint)
                        .child(if open { "lines" } else { "lines, folded" }),
                ),
        )
        .child(div().flex_1())
        .child(toggle)
        .children(changes)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::can_background;
    use crate::code::{ToolCall, ToolOutput};
    use serde_json::json;

    #[test]
    fn only_a_running_foreground_command_moves_to_the_background() {
        let call = |input: serde_json::Value, done: bool| ToolCall {
            id: "c".into(),
            input,
            output: done.then(ToolOutput::default),
        };
        assert!(can_background("Bash", &call(json!({ "command": "npm test" }), false)));
        assert!(!can_background("Bash", &call(json!({ "command": "npm test" }), true)));
        assert!(!can_background(
            "Bash",
            &call(json!({ "command": "npm run dev", "run_in_background": true }), false)
        ));
        assert!(!can_background("Read", &call(json!({ "file_path": "/a" }), false)));
    }
}
