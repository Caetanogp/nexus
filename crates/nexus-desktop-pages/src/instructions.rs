//! Settings › Skills › Instructions: the person's instructions, which every agent session Nexus starts for them
//! reads first. Gateway keeps them (`/v1/agent-instructions`); the host writes them into the agent's own
//! instructions file (`~/.claude/CLAUDE.md`, `~/.codex/AGENTS.md`) when a cloud session starts.

use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use serde_json::{Value, json};

use super::{Ctx, Load, Verb, fetch, palette, ui};

pub const NATIVE: bool = true;

pub fn build(ctx: Ctx, window: &mut Window, cx: &mut App) -> Option<AnyView> {
    Some(cx.new(|cx| InstructionsPage::new(ctx, window, cx)).into())
}

pub(super) fn build_locked(cx: &mut App) -> AnyView {
    ui::locked_page(cx, |palette| {
        v_flex()
            .gap(px(12.))
            .child(ui::lead(LEAD, palette))
            .child(ui::disabled_button("instructions-save", "Save", palette))
            .into_any_element()
    })
}

const LEAD: &str = "Every cloud agent session Nexus starts for you reads these first. \
     Write how you like to work: your style, your tools, what to always or never do.";

/// What Gateway holds.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Saved {
    pub text: String,
    pub version: i64,
}

impl Saved {
    pub(crate) fn of(value: &Value) -> Saved {
        Saved {
            text: value
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            version: value.get("version").and_then(Value::as_i64).unwrap_or(0),
        }
    }
}

/// A Gateway refusal in the person's words.
pub(crate) fn problem(error: nexus_client::Error) -> String {
    match &error {
        // A Gateway without the routes answers as an unknown path: 404, or 405 where a wider route takes the path.
        nexus_client::Error::Core(core) if matches!(core.status, 404 | 405) => {
            "Your Nexus account does not keep instructions yet. Ask your administrator to turn them on.".into()
        }
        nexus_client::Error::Core(core) => match core.code.as_deref() {
            Some("instructions_too_long") => "Instructions are at most 64 KiB. Shorten them and save again.".into(),
            Some("precondition_failed") => {
                "They changed elsewhere since you opened them. Copy your text, reload, then save again.".into()
            }
            _ => core.message.clone(),
        },
        other => other.to_string(),
    }
}

pub(crate) struct InstructionsPage {
    ctx: Ctx,
    marker: Option<String>,
    saved: Load<Saved>,
    text: Entity<TextareaState>,
    /// Loaded text the editor has not shown yet.
    fill: Option<String>,
    busy: bool,
    problem: Option<String>,
    notice: Option<String>,
}

impl InstructionsPage {
    fn new(ctx: Ctx, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let marker = ctx.gateway.marker();
        let text = cx.new(|cx| TextareaState::new(window, cx).rows(14));
        let mut page = Self {
            ctx,
            marker,
            saved: Load::Loading,
            text,
            fill: None,
            busy: false,
            problem: None,
            notice: None,
        };
        page.load(window, cx);
        page
    }

    fn current(&self) -> bool {
        self.marker.is_some() && self.marker == self.ctx.gateway.marker()
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current() || self.busy {
            return;
        }
        self.saved = Load::Loading;
        let request = self
            .ctx
            .gateway
            .request_typed(Verb::Get, nexus_client::agent_instructions::MINE.into(), None);
        let _ = window;
        fetch(cx, request, move |this, result, cx| {
            match result {
                Ok(value) => {
                    let saved = Saved::of(&value);
                    // The editor takes the text at the next draw, which has the window.
                    this.fill = Some(saved.text.clone());
                    this.saved = Load::Ready(saved);
                }
                Err(error) => this.saved = Load::Failed(problem(error).into()),
            }
            cx.notify();
        });
        cx.notify();
    }

    fn dirty(&self, cx: &App) -> bool {
        match &self.saved {
            Load::Ready(saved) => self.text.read(cx).value() != saved.text.as_str(),
            _ => false,
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if !self.current() || self.busy {
            return;
        }
        let Load::Ready(saved) = &self.saved else { return };
        let text = self.text.read(cx).value().to_string();
        if text.len() > nexus_client::agent_instructions::MAX_BYTES {
            self.problem = Some("Instructions are at most 64 KiB. Shorten them and save again.".into());
            cx.notify();
            return;
        }
        let _ = saved;
        self.busy = true;
        self.problem = None;
        self.notice = None;
        let request = self.ctx.gateway.request_typed(
            Verb::Put,
            nexus_client::agent_instructions::MINE.into(),
            Some(json!({ "text": text })),
        );
        fetch(cx, request, move |this, result, cx| {
            this.busy = false;
            match result {
                Ok(value) => {
                    this.saved = Load::Ready(Saved::of(&value));
                    this.notice = Some("Saved. New agent sessions get them.".into());
                }
                Err(error) => this.problem = Some(problem(error)),
            }
            cx.notify();
        });
        cx.notify();
    }
}

impl Render for InstructionsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(cx);
        if let Some(text) = self.fill.take() {
            self.text.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        if !self.current() {
            return ui::empty(
                "Sign-in changed",
                "Open Instructions again for your current account.",
                palette,
            );
        }
        let mut page = v_flex().w_full().gap(px(12.)).child(ui::lead(LEAD, palette));
        match &self.saved {
            Load::Loading => return page.child(ui::note("Loading your instructions…", palette)),
            Load::Failed(error) => {
                return page.child(ui::error_line(error.clone(), palette)).child(
                    ui::button("instructions-retry", "Try again", palette)
                        .on_click(cx.listener(|this, _, window, cx| this.load(window, cx))),
                );
            }
            Load::Ready(_) => {}
        }
        let dirty = self.dirty(cx);
        page = page.child(
            div()
                .id("instructions-editor")
                .p(px(10.))
                .rounded(px(8.))
                .bg(palette.hover)
                .font_family(ui::MONO)
                .child(Textarea::new(&self.text).appearance(false).disabled(self.busy)),
        );
        let save = if self.busy {
            ui::disabled_button("instructions-save", "Saving…", palette)
        } else if dirty {
            ui::primary_button("instructions-save", "Save", palette)
                .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
        } else {
            ui::disabled_button("instructions-save", "Save", palette)
        };
        page.child(h_flex().gap(px(8.)).child(save))
            .children(self.problem.clone().map(|error| ui::error_line(error, palette)))
            .children(self.notice.clone().map(|notice| ui::note(notice, palette)))
            .child(ui::note(
                "Each project can have its own instructions too: open the project and choose Instructions.",
                palette,
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::{Saved, problem};
    use serde_json::json;

    fn refused(status: u16, code: Option<&str>) -> nexus_client::Error {
        nexus_client::Error::Core(Box::new(nexus_client::CoreError {
            status,
            code: code.map(String::from),
            message: "Gateway's words".into(),
            interval: None,
            details: None,
        }))
    }

    #[test]
    fn a_gateway_without_instructions_says_so_and_a_stale_save_asks_to_reload() {
        for status in [404, 405] {
            assert!(problem(refused(status, None)).starts_with("Your Nexus account does not keep instructions"));
        }
        assert!(problem(refused(412, Some("precondition_failed"))).starts_with("They changed elsewhere"));
        assert!(problem(refused(413, Some("instructions_too_long"))).starts_with("Instructions are at most 64 KiB"));
        assert_eq!(problem(refused(500, None)), "Gateway's words");
    }

    #[test]
    fn saved_reads_text_and_version() {
        let saved = Saved::of(&json!({ "text": "Be brief.", "version": 3, "sha256": "x" }));
        assert_eq!(
            saved,
            Saved {
                text: "Be brief.".into(),
                version: 3
            }
        );
        assert_eq!(Saved::of(&json!({})), Saved::default());
    }
}
