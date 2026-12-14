use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::component::input::{CompletionProvider, DefinitionProvider, EditorState, HoverProvider, Rope};
use gpui_kit::*;
use lsp_types::{
    CompletionContext, CompletionResponse, CompletionTextEdit, GotoDefinitionResponse, Hover, Location, LocationLink,
};
use serde_json::Value;
use url::Url;

use super::super::language_server::{Document, Feature, text};
use super::{Body, FileView, FileViewEvent, Place, State};

pub(super) struct Binding {
    pub(super) document: Option<Document>,
    _task: Task<()>,
}

impl Drop for Binding {
    fn drop(&mut self) {
        if let Some(document) = &self.document {
            document.close();
        }
    }
}

impl FileView {
    pub(super) fn connect_language_server(&mut self, cx: &mut Context<Self>) {
        if cx.is_test() || !crate::services::config::ide_beta_enabled() || !self.is_current() {
            return;
        }
        let (
            Some(servers),
            Place::Here(Ok(folder)),
            State::Ready {
                preview,
                body: Body::Code { local: Some(local), .. },
            },
        ) = (&self.tabbed, &self.place, &mut self.state)
        else {
            return;
        };
        if local.language.is_some() {
            return;
        }
        let servers = servers.clone();
        let scope = folder.path.clone();
        let file = PathBuf::from(&preview.path);
        let permit = self.lifetime.capture();
        let valid = permit.guard();
        let connecting = cx
            .background_executor()
            .spawn(async move { servers.connection(&scope, &file, valid) });
        let task = cx.spawn(async move |this, cx| {
            let Some(connection) = connecting.await else {
                return;
            };
            if !permit.current() {
                return;
            }
            let Ok(Some((editor, document, mut updates))) = this.update(cx, |this, cx| {
                let State::Ready {
                    body:
                        Body::Code {
                            editor,
                            local: Some(local),
                        },
                    ..
                } = &mut this.state
                else {
                    return None;
                };
                let binding = local.language.as_mut()?;
                let (document, updates) = connection.open(editor.read(cx).text().clone());
                binding.document = Some(document.clone());
                let provider = Rc::new(Provider {
                    editor: editor.downgrade(),
                    document: document.clone(),
                });
                let view = cx.entity().downgrade();
                let source = document.uri().clone();
                editor.update(cx, |editor, cx| {
                    let lsp = editor.lsp_mut();
                    lsp.hover_provider = Some(provider.clone());
                    lsp.definition_provider = Some(provider);
                    lsp.show_document = Some(Rc::new(move |params, _, cx| {
                        let Ok(target) = Url::parse(params.uri.as_str()) else {
                            return true;
                        };
                        if target == source {
                            return false;
                        }
                        if let Some(position) = params.selection.map(|range| range.start)
                            && let Ok(path) = target.to_file_path()
                            && let Ok(path) = path.into_os_string().into_string()
                        {
                            let view = view.clone();
                            cx.defer(move |cx| {
                                if let Some(view) = view.upgrade() {
                                    view.update(cx, |view, cx| {
                                        if view.is_current() {
                                            cx.emit(FileViewEvent::Definition(path, position));
                                        }
                                    });
                                }
                            });
                        }
                        true
                    }));
                    cx.notify();
                });
                let editor = editor.downgrade();
                this.refresh_completion_provider(cx);
                Some((editor, document, updates))
            }) else {
                return;
            };
            while let Some(report) = updates.recv().await {
                if !permit.current() {
                    return;
                }
                if document.version() == report.version {
                    let updated = editor.update(cx, |editor, cx| {
                        let text = editor.text().clone();
                        if let Some(diagnostics) = editor.diagnostics_mut() {
                            diagnostics.reset(&text);
                            diagnostics.extend(report.diagnostics);
                            cx.notify();
                        }
                    });
                    if updated.is_err() {
                        return;
                    }
                }
            }
        });
        local.language = Some(Binding {
            document: None,
            _task: task,
        });
    }
}

pub(super) fn completion_provider(editor: &Entity<EditorState>, document: Document) -> Rc<dyn CompletionProvider> {
    Rc::new(Provider {
        editor: editor.downgrade(),
        document,
    })
}

struct Provider {
    editor: WeakEntity<EditorState>,
    document: Document,
}

impl Provider {
    fn request<R: Send + 'static>(
        &self,
        text: &Rope,
        offset: usize,
        feature: Feature,
        empty: R,
        decode: impl FnOnce(Value, &Rope, &Url) -> R + Send + 'static,
        cx: &mut App,
    ) -> Task<anyhow::Result<R>> {
        let editor = self.editor.clone();
        let document = self.document.clone();
        let text = text.clone();
        cx.spawn(async move |cx| {
            // Completion can be triggered inside the edit that also emits Change. Read the editor
            // after that edit has settled, and reject hover requests for an older snapshot.
            let current = cx.update(|cx| editor.upgrade().is_some_and(|editor| editor.read(cx).text() == &text));
            if !current {
                return Ok(empty);
            }
            let version = document.version();
            let Some(reply) = document.query(version, feature, offset) else {
                return Ok(empty);
            };
            let Ok(Ok(value)) = reply.await else {
                return Ok(empty);
            };
            if version != document.version() {
                return Ok(empty);
            }
            let uri = document.uri().clone();
            let answer = cx
                .background_executor()
                .spawn(async move { decode(value, &text, &uri) })
                .await;
            Ok(if version == document.version() { answer } else { empty })
        })
    }
}

impl CompletionProvider for Provider {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        trigger: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<CompletionResponse>> {
        self.request(
            text,
            offset,
            Feature::Completion(trigger),
            CompletionResponse::Array(Vec::new()),
            completions,
            cx,
        )
    }

    fn is_completion_trigger(&self, _: usize, inserted: &str, _: &mut App) -> bool {
        let mut chars = inserted.chars();
        self.document.version() != 0
            && chars
                .next()
                .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | ':' | '>'))
            && chars.next().is_none()
    }
}

impl HoverProvider for Provider {
    fn hover(&self, text: &Rope, offset: usize, _: &mut Window, cx: &mut App) -> Task<anyhow::Result<Option<Hover>>> {
        self.request(
            text,
            offset,
            Feature::Hover,
            None,
            |value, text, _| {
                let mut hover: Hover = serde_json::from_value(value).ok()?;
                hover.range = hover.range.and_then(|range| text::editor_range(text, range));
                Some(hover)
            },
            cx,
        )
    }
}

impl DefinitionProvider for Provider {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<Vec<LocationLink>>> {
        self.request(text, offset, Feature::Definition, Vec::new(), definitions, cx)
    }
}

fn completions(value: Value, text: &Rope, _: &Url) -> CompletionResponse {
    let Ok(mut response) = serde_json::from_value::<CompletionResponse>(value) else {
        return CompletionResponse::Array(Vec::new());
    };
    let items = match &mut response {
        CompletionResponse::Array(items) => items,
        CompletionResponse::List(list) => &mut list.items,
    };
    items.retain_mut(|item| {
        // The editor applies the main completion edit. Items that require other edits, such as
        // inserting an import, would leave invalid code if accepted by themselves.
        if item
            .additional_text_edits
            .as_ref()
            .is_some_and(|edits| !edits.is_empty())
        {
            return false;
        }
        match &mut item.text_edit {
            None => true,
            Some(edit) => match edit {
                CompletionTextEdit::Edit(edit) => {
                    let Some(range) = text::editor_range(text, edit.range) else {
                        return false;
                    };
                    edit.range = range;
                    true
                }
                CompletionTextEdit::InsertAndReplace(edit) => {
                    let Some(insert) = text::editor_range(text, edit.insert) else {
                        return false;
                    };
                    let Some(replace) = text::editor_range(text, edit.replace) else {
                        return false;
                    };
                    edit.insert = insert;
                    edit.replace = replace;
                    true
                }
            },
        }
    });
    response
}

fn definitions(value: Value, text: &Rope, source: &Url) -> Vec<LocationLink> {
    let Ok(response) = serde_json::from_value::<GotoDefinitionResponse>(value) else {
        return Vec::new();
    };
    let locations = match response {
        GotoDefinitionResponse::Scalar(location) => vec![location_link(location)],
        GotoDefinitionResponse::Array(locations) => locations.into_iter().map(location_link).collect(),
        GotoDefinitionResponse::Link(links) => links,
    };
    locations
        .into_iter()
        .filter_map(|mut link| {
            let target = Url::parse(link.target_uri.as_str()).ok()?;
            target.to_file_path().ok()?;
            link.origin_selection_range = link
                .origin_selection_range
                .and_then(|range| text::editor_range(text, range));
            if &target == source {
                link.target_range = text::editor_range(text, link.target_range)?;
                link.target_selection_range = text::editor_range(text, link.target_selection_range)?;
            }
            Some(link)
        })
        .collect()
}

fn location_link(location: Location) -> LocationLink {
    LocationLink {
        origin_selection_range: None,
        target_uri: location.uri,
        target_range: location.range,
        target_selection_range: location.range,
    }
}
