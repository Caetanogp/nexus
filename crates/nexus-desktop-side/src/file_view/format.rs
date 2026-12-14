use gpui_kit::component::input::{EditorState, Rope, TabSize};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::*;
use lsp_types::FormattingOptions;

use super::super::language_server::{Feature, QueryError, formatting::Patch};
use super::{Body, FileView, FormatDocument, State};
use crate::palette::Palette;

enum Failure {
    Server(QueryError),
    Disconnected,
    InvalidEdits,
}

impl Failure {
    fn notice(self) -> String {
        match self {
            Self::Server(QueryError::Unsupported) => {
                "This language server does not support document formatting.".into()
            }
            Self::Server(QueryError::Stale) => "The buffer changed during formatting. Try again.".into(),
            Self::Server(QueryError::TimedOut) => "The language server timed out while formatting.".into(),
            Self::Server(QueryError::Rejected(message)) => format!("Could not format the file. {message}"),
            Self::Disconnected => "Formatting requires a connected language server.".into(),
            Self::InvalidEdits => "The language server returned invalid formatting edits.".into(),
        }
    }
}

impl FileView {
    pub(super) fn format_button(&self, palette: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let local = self.local_document()?;
        let document = local.language.as_ref()?.document.as_ref()?;
        if !document.connected() {
            return None;
        }

        let hint = if cfg!(target_os = "macos") {
            "Format document (⇧⌥F)"
        } else {
            "Format document (Shift+Alt+F)"
        };
        Some(
            div()
                .id("file-format-document")
                .role(accesskit::Role::Button)
                .aria_label("Format document")
                .flex_none()
                .h(px(26.))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.muted)
                .when(local.formatting.is_none(), |button| {
                    button
                        .cursor_pointer()
                        .hover(|style| style.bg(palette.hover))
                        .on_click(cx.listener(|view, _, window, cx| view.format(&FormatDocument, window, cx)))
                })
                .child("Format")
                .tooltip(move |window, cx| Tooltip::new(hint).build(window, cx))
                .into_any_element(),
        )
    }

    pub(super) fn format(&mut self, _: &FormatDocument, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_current() {
            return;
        }
        let State::Ready {
            body: Body::Code {
                editor,
                local: Some(local),
            },
            ..
        } = &mut self.state
        else {
            return;
        };
        if local.formatting.is_some() {
            return;
        }

        let tab = TabSize::default();
        let options = FormattingOptions {
            tab_size: tab.tab_size as u32,
            insert_spaces: !tab.hard_tabs,
            ..FormattingOptions::default()
        };
        let Some((document, version, reply)) = local
            .language
            .as_ref()
            .and_then(|language| language.document.clone())
            .and_then(|document| {
                let version = document.version();
                let reply = document.query(version, Feature::Format(options), 0)?;
                Some((document, version, reply))
            })
        else {
            self.notice = Some(Failure::Disconnected.notice().into());
            cx.notify();
            return;
        };
        let source = editor.read(cx).text().clone();
        let editor_id = editor.entity_id();
        let permit = self.lifetime.capture();
        if !local.saving() {
            self.notice = None;
        }
        local.formatting = Some(cx.spawn_in(window, async move |this, cx| {
            let result = match reply.await {
                Ok(Ok(value)) if permit.current() && document.version() == version => {
                    let source = source.clone();
                    cx.background_executor()
                        .spawn(async move { Patch::read(&source, value).map_err(|_| Failure::InvalidEdits) })
                        .await
                }
                Ok(Err(error)) => Err(Failure::Server(error)),
                Ok(Ok(_)) => Err(Failure::Server(QueryError::Stale)),
                Err(_) => Err(Failure::Disconnected),
            };
            if !permit.current() {
                return;
            }
            drop(this.update_in(cx, |view, window, cx| {
                let State::Ready {
                    body:
                        Body::Code {
                            editor,
                            local: Some(local),
                        },
                    ..
                } = &mut view.state
                else {
                    return;
                };
                if editor.entity_id() != editor_id || local.formatting.take().is_none() {
                    return;
                }
                let result = if document.version() == version && editor.read(cx).text() == &source {
                    result
                } else {
                    Err(Failure::Server(QueryError::Stale))
                };
                match result {
                    Ok(Some(patch)) => editor.update(cx, |editor, cx| apply(editor, &source, patch, window, cx)),
                    Ok(None) if !local.saving() => view.notice = Some("Already formatted.".into()),
                    Err(error) if !local.saving() => view.notice = Some(error.notice().into()),
                    _ => {}
                }
                cx.notify();
            }));
        }));
        cx.notify();
    }
}

pub(super) fn apply(
    editor: &mut EditorState,
    source: &Rope,
    patch: Patch,
    window: &mut Window,
    cx: &mut Context<EditorState>,
) {
    let selection = patch.selection(source, editor.selected_range());
    let reversed = editor.is_selection_reversed();
    let scroll = editor.scroll_offset();
    // The native full-text replacement is one atomic undo entry. It emits the
    // same Change event as typing, so Save, LSP and Git all see the new buffer.
    editor.replace_all(patch.into_text(), window, cx);
    editor.set_selected_range_with_direction(selection, reversed, cx);
    editor.set_scroll_offset(scroll, cx);
}
