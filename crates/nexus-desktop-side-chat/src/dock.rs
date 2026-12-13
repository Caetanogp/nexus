//! The side chat dock, as the session's: notes, a secret or question card, the command tray, the queued chips, and
//! the composer.
use super::*;
use crate::palette::Palette;
use crate::ui::card_buttons::{answer_button, reason_field};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
impl SideChat {
    pub(super) fn render_dock(&self, window: &Window, p: Palette, cx: &mut Context<Self>) -> Div {
        let id = self.summary.id.clone();
        let line = |text: String, color| div().px(px(4.)).text_size(px(12.)).text_color(color).child(text);
        let mut dock = v_flex().px(px(12.)).pb(px(12.)).pt(px(8.)).gap(px(8.)).flex_none();
        if !self.ready {
            dock = dock.child(line("Reconnecting to the side chat…".into(), p.muted));
        }
        if let Some(problem) = &self.problem {
            dock = dock.child(line(problem.clone(), p.destructive));
        }
        if let Some(note) = &self.note {
            dock = dock.child(line(note.clone(), p.muted));
        }
        // Dictation's note, while this composer dictates (`dictation.rs`).
        if let Some(note) = self.render_dictation_note(p, cx) {
            dock = dock.child(note);
        }
        // The used-up budget's amber line, as over the session's composer (`limit_line.rs`).
        if let Some(budget) = self.budget_note() {
            dock = dock.child(line(budget, p.warning).debug_selector(|| "side-budget".into()));
        }
        if self.summary.pending.is_some() {
            dock = dock.child(line("Settings changes await the agent.".into(), p.faint));
        }
        if self.secret_id.is_some() {
            let mut card = v_flex()
                .w_full()
                .p(px(12.))
                .gap(px(8.))
                .rounded(px(16.))
                .bg(p.raised)
                .border_1()
                .border_color(p.border);
            if let Runs::Here(runner) = &self.runs
                && let Some(secret) = runner.secret_request(&id)
            {
                card = card
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(secret.name),
                    )
                    .child(div().text_size(px(13.)).text_color(p.muted).child(secret.reason));
            }
            dock = dock.child(
                card.child(h_flex().child(reason_field(&self.secret, p))).child(
                    h_flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            answer_button("side-secret-decline", "Decline", false, !self.sending, p)
                                .on_click(cx.listener(|this, _, window, cx| this.answer_secret(false, window, cx))),
                        )
                        .child(
                            answer_button("side-secret-provide", "Provide privately", true, !self.sending, p)
                                .on_click(cx.listener(|this, _, window, cx| this.answer_secret(true, window, cx))),
                        ),
                ),
            );
        } else if let Some(block @ Block::Approval { tool, .. }) = code::pending_approval(&self.blocks)
            && tool != crate::models::agent_questions::QUESTION_TOOL
            && tool != crate::models::agent_questions::PLAN_TOOL
        {
            let composer = self.render_message_composer(window, p, cx).into_any_element();
            dock = dock
                .child(self.render_tool_permission(block, p, cx))
                .child(self.with_tray(composer, p, cx));
        } else if let Some(Block::Approval {
            tool,
            input,
            description,
            ..
        }) = code::pending_approval(&self.blocks)
        {
            let question = tool == crate::models::agent_questions::QUESTION_TOOL;
            let mut card = v_flex()
                .w_full()
                .p(px(12.))
                .gap(px(8.))
                .rounded(px(16.))
                .bg(p.raised)
                .border_1()
                .border_color(p.border)
                .text_size(px(13.))
                .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).child(
                    description.clone().unwrap_or_else(|| {
                        if question {
                            "The agent asks you".into()
                        } else {
                            format!("Allow {tool}?")
                        }
                    }),
                ));
            if question {
                for (ix, question) in crate::models::agent_questions::questions_of(input).iter().enumerate() {
                    card = card.child(div().text_color(p.foreground).child(question.question.clone()));
                    if let Some(field) = self.answers.get(ix) {
                        for (option, description) in &question.options {
                            let option = option.clone();
                            let field = field.clone();
                            let multi = question.multi;
                            card = card.child(
                                crate::ui::menu::menu_row(
                                    SharedString::from(format!("side-question-{ix}-{option}")),
                                    option.clone().into(),
                                    description.clone().map(Into::into),
                                    false,
                                    p,
                                )
                                .on_click(cx.listener(move |_, _, window, cx| {
                                    field.update(cx, |field, cx| {
                                        let current = field.value().to_string();
                                        field.set_value(
                                            if multi && !current.trim().is_empty() {
                                                format!("{current}; {option}")
                                            } else {
                                                option.clone()
                                            },
                                            window,
                                            cx,
                                        );
                                    });
                                })),
                            );
                        }
                        card = card.child(h_flex().child(reason_field(field, p)));
                    }
                }
            } else if tool == crate::models::agent_questions::PLAN_TOOL {
                card = card.child(
                    div()
                        .text_color(p.muted)
                        .child(crate::models::agent_questions::plan_of(input).to_string()),
                );
            } else {
                card = card.child(div().text_color(p.muted).child(input.to_string()));
            }
            dock = dock.child(
                card.child(
                    h_flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            answer_button(
                                "side-deny",
                                if question { "Skip" } else { "Deny" },
                                false,
                                !self.sending,
                                p,
                            )
                            .on_click(cx.listener(|this, _, window, cx| this.answer("deny", window, cx))),
                        )
                        .child(
                            answer_button(
                                "side-allow",
                                if question { "Send answers" } else { "Allow" },
                                true,
                                !self.sending,
                                p,
                            )
                            .on_click(cx.listener(|this, _, window, cx| this.answer("allow", window, cx))),
                        ),
                ),
            );
        } else if self.editing.is_some() {
            // While a message is edited, the editor is the one place to type.
            let composer = self.render_message_composer(window, p, cx).into_any_element();
            let composer = nexus_desktop_composer::message_editor::quiet(composer).into_any_element();
            dock = dock.child(self.with_tray(composer, p, cx));
        } else {
            let composer = self.render_message_composer(window, p, cx).into_any_element();
            dock = dock.child(self.with_tray(composer, p, cx));
        }
        dock
    }

    /// The composer with its tray over it, as the session's (`composer_tray`): the queued messages, already sent and
    /// waiting for the turn. The stacked replies belong to the message being written, so they stay in the box
    /// (`message_composer.rs`). A classic composer (Settings › Appearance › Minimal composer off) has no tray: the
    /// queue sits over the box.
    fn with_tray(&self, composer: AnyElement, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        if !crate::paths::minimal_composer() {
            return v_flex()
                .w_full()
                .children(self.render_queued(p, cx))
                .child(composer)
                .into_any_element();
        }
        let queued = self
            .render_queued(p, cx)
            .map(|queued| div().w_full().pt(px(8.)).px(px(8.)).child(queued).into_any_element());
        let shown = queued.is_some();
        let tray = crate::ui::composer_parts::composer_tray(false, p).children(queued);
        v_flex()
            .w_full()
            .child(crate::motion::reveal(
                "side-composer-tray",
                shown,
                Some(tray.into_any_element()),
            ))
            .child(composer)
            .into_any_element()
    }
}
