use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::component::input::{CompletionProvider, EditorState, Rope};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::*;
use lsp_types::{
    CompletionContext, CompletionResponse, InlineCompletionContext, InlineCompletionItem, InlineCompletionResponse,
};

use super::{Body, FileView, State};
use crate::file_lifetime::Guard;
use crate::files;
use crate::gateway::Verb;
use crate::gateway::account::AccountGateway;
use crate::palette::Palette;

mod plan;
mod prompt;

const DEBOUNCE: Duration = Duration::from_millis(900);
const REQUEST_INTERVAL: Duration = Duration::from_millis(900);
const RETRY_INTERVAL: Duration = Duration::from_secs(12);
const OFF_HINT: &str = "Enable AI completions for this project using your ChatGPT plan. Sends nearby code to Codex.";

pub(crate) struct Project {
    account: AccountGateway,
    valid: Guard,
    mode: Mode,
    generation: u64,
    setup: Option<Task<()>>,
}

enum Mode {
    Off(Option<&'static str>),
    Checking,
    On(Enabled),
}

struct Enabled {
    client: plan::Client,
    stopped: Arc<AtomicBool>,
    available_at: Instant,
}

impl Drop for Enabled {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
    }
}

impl Project {
    pub(crate) fn new(account: AccountGateway, valid: Guard) -> Self {
        let credential = account.clone();
        Self {
            account,
            valid: Arc::new(move || valid() && credential.current()),
            mode: Mode::Off(None),
            generation: 0,
            setup: None,
        }
    }

    fn enabled(&self) -> bool {
        matches!(self.mode, Mode::On(_))
    }

    fn notice(&self) -> Option<&'static str> {
        match self.mode {
            Mode::Off(problem) => problem,
            Mode::Checking => Some("Checking ChatGPT plan access…"),
            Mode::On(_) => None,
        }
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.setup = None;
        if !matches!(self.mode, Mode::Off(_)) {
            self.mode = Mode::Off(None);
            cx.notify();
            return;
        }
        if !(self.valid)() {
            return;
        }
        self.mode = Mode::Checking;
        let policy = self
            .account
            .request(Verb::Get, nexus_client::team::ORG_SETTINGS.into(), None);
        let generation = self.generation;
        let valid = self.valid.clone();
        self.setup = Some(cx.spawn(async move |this, cx| {
            // The organization read contains no source. Codex handles subscription inference locally.
            let client = match policy.await {
                Ok(settings) if settings["agentSubscriptions"] == true && valid() => {
                    let task = crate::code_run::runtime().spawn(plan::Client::discover());
                    let _cancel = plan::Abort(task.abort_handle());
                    task.await.unwrap_or(Err(plan::Problem::Unavailable))
                }
                Ok(_) => Err(plan::Problem::Policy),
                Err(_) => Err(plan::Problem::PolicyUnavailable),
            };
            if valid() {
                drop(this.update(cx, |project, cx| {
                    if generation == project.generation {
                        project.mode = match client {
                            Ok(client) => Mode::On(Enabled {
                                client,
                                stopped: Arc::new(AtomicBool::new(false)),
                                available_at: Instant::now(),
                            }),
                            Err(problem) => Mode::Off(Some(problem.message())),
                        };
                        cx.notify();
                    }
                }));
            }
        }));
        cx.notify();
    }

    fn begin(&mut self) -> Option<(u64, plan::Client, Arc<AtomicBool>)> {
        let Mode::On(enabled) = &mut self.mode else {
            return None;
        };
        let now = Instant::now();
        if now < enabled.available_at || !(self.valid)() {
            return None;
        }
        enabled.available_at = now + REQUEST_INTERVAL;
        Some((self.generation, enabled.client.clone(), enabled.stopped.clone()))
    }

    fn failed(&mut self, generation: u64, problem: plan::Problem, cx: &mut Context<Self>) {
        if generation != self.generation || !(self.valid)() {
            return;
        }
        if matches!(problem, plan::Problem::Auth | plan::Problem::Configuration) {
            self.mode = Mode::Off(Some(problem.message()));
            cx.notify();
        } else if let Mode::On(enabled) = &mut self.mode {
            enabled.available_at = Instant::now() + RETRY_INTERVAL;
        }
    }
}

pub(super) struct Binding {
    project: Entity<Project>,
    focus: FocusHandle,
    _changed: Subscription,
}

impl FileView {
    pub(super) fn set_completion_project(&mut self, project: Entity<Project>, cx: &mut Context<Self>) {
        let changed = cx.observe(&project, |view, _, cx| {
            view.refresh_completion_provider(cx);
            cx.notify();
        });
        self.completion = Some(Binding {
            project,
            focus: cx.focus_handle(),
            _changed: changed,
        });
        self.refresh_completion_provider(cx);
    }

    pub(super) fn refresh_completion_provider(&mut self, cx: &mut Context<Self>) {
        let State::Ready {
            preview,
            body: Body::Code {
                editor,
                local: Some(local),
            },
        } = &self.state
        else {
            return;
        };
        let fallback = local
            .language
            .as_ref()
            .and_then(|binding| binding.document.clone())
            .map(|document| super::language::completion_provider(editor, document));
        let language = files::language_of(&preview.path);
        let mut source = fallback.clone();
        if let Some(binding) = &mut self.completion {
            let active = binding.project.read(cx).enabled() && eligible(&self.path, &preview.path);
            if active {
                source = Some(Rc::new(Provider {
                    fallback,
                    project: binding.project.downgrade(),
                    editor: editor.downgrade(),
                    focus: editor.read(cx).focus_handle(cx),
                    valid: self.lifetime.capture().guard(),
                    language,
                }));
            }
        }
        editor.update(cx, |editor, cx| {
            editor.lsp_mut().completion_provider = source;
            cx.notify();
        });
    }

    pub(super) fn completion_status(&self, cx: &App) -> Option<&'static str> {
        self.completion_for_file()?.read(cx).notice()
    }

    pub(super) fn completion_button(&self, palette: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let project = self.completion_for_file()?;
        let on = project.read(cx).enabled();
        let hint = if on {
            "Disable AI completions for this project"
        } else {
            OFF_HINT
        };
        let project = project.clone();
        let focus = self.completion.as_ref()?.focus.clone();
        Some(
            div()
                .id("file-ai-completions")
                .track_focus(&focus)
                .aria_label(hint)
                .flex_none()
                .px(px(8.))
                .h(px(26.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if on { palette.foreground } else { palette.muted })
                .when(on, |button| button.bg(palette.selected))
                .hover(|style| style.bg(palette.hover))
                .cursor_pointer()
                .child("AI")
                .tooltip(move |window, cx| Tooltip::new(hint).build(window, cx))
                .on_click(move |_, window, cx| {
                    focus.focus(window, cx);
                    project.update(cx, Project::toggle);
                })
                .into_any_element(),
        )
    }

    fn completion_for_file(&self) -> Option<&Entity<Project>> {
        let State::Ready {
            preview,
            body: Body::Code { local: Some(_), .. },
        } = &self.state
        else {
            return None;
        };
        self.completion
            .as_ref()
            .filter(|_| eligible(&self.path, &preview.path))
            .map(|binding| &binding.project)
    }
}

fn eligible(selected: &str, target: &str) -> bool {
    files::language_of(target) != "text"
        && prompt::eligible_path(Path::new(selected))
        && prompt::eligible_path(Path::new(target))
}

struct Provider {
    fallback: Option<Rc<dyn CompletionProvider>>,
    project: WeakEntity<Project>,
    editor: WeakEntity<EditorState>,
    focus: FocusHandle,
    valid: Guard,
    language: &'static str,
}

impl CompletionProvider for Provider {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        trigger: CompletionContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<CompletionResponse>> {
        self.fallback.as_ref().map_or_else(
            || Task::ready(Ok(CompletionResponse::Array(Vec::new()))),
            |provider| provider.completions(text, offset, trigger, window, cx),
        )
    }

    fn is_completion_trigger(&self, offset: usize, typed: &str, cx: &mut App) -> bool {
        self.fallback
            .as_ref()
            .is_some_and(|provider| provider.is_completion_trigger(offset, typed, cx))
    }

    fn inline_completion_debounce(&self) -> Duration {
        DEBOUNCE
    }

    fn inline_completion(
        &self,
        text: &Rope,
        offset: usize,
        _: InlineCompletionContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<InlineCompletionResponse>> {
        let empty = || InlineCompletionResponse::Array(Vec::new());
        if !self.focus.is_focused(window) || !(self.valid)() {
            return Task::ready(Ok(empty()));
        }
        let Some(context) = prompt::Context::at(text, offset, self.language) else {
            return Task::ready(Ok(empty()));
        };
        let editor = self.editor.clone();
        let project = self.project.clone();
        let valid = self.valid.clone();
        let text = text.clone();
        cx.spawn(async move |cx| {
            let current = |cx: &App| {
                valid()
                    && editor.upgrade().is_some_and(|editor| {
                        let state = editor.read(cx);
                        state.text() == &text && state.cursor() == offset && state.selected_range().is_empty()
                    })
            };
            let Some((generation, client, stopped)) = cx.update(|cx| {
                if !current(cx) {
                    return None;
                }
                project.update(cx, |project, _| project.begin()).ok().flatten()
            }) else {
                return Ok(empty());
            };
            let prompt = context.payload();
            let permitted = {
                let stopped = stopped.clone();
                let valid = valid.clone();
                Arc::new(move || !stopped.load(Ordering::Acquire) && valid()) as Guard
            };
            let task = crate::code_run::runtime().spawn(client.complete(prompt, permitted));
            let _cancel = plan::Abort(task.abort_handle());
            let answer = task.await.unwrap_or(Err(plan::Problem::Unavailable));
            if stopped.load(Ordering::Acquire) || !cx.update(|cx| current(cx)) {
                return Ok(empty());
            }
            let result = match answer {
                Ok(answer) => answer.and_then(|text| context.insertion(&text)),
                Err(problem) => {
                    drop(project.update(cx, |project, cx| project.failed(generation, problem, cx)));
                    None
                }
            };
            Ok(InlineCompletionResponse::Array(
                result
                    .map(|insert_text| InlineCompletionItem {
                        insert_text,
                        filter_text: None,
                        insert_text_format: Some(lsp_types::InsertTextFormat::PLAIN_TEXT),
                        range: None,
                        command: None,
                    })
                    .into_iter()
                    .collect(),
            ))
        })
    }
}
