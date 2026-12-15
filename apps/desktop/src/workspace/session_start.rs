//! The pending linked-session decision, before other dock questions.
use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::session_choice::{Preference, StartChoice};

use super::action_card::ActionTarget;
use super::code_dock::{agent_name, answer_button, card, card_head};
use super::{View, Workspace};
use crate::agents::modes::MODES;
use crate::palette::Palette;

pub(super) use nexus_desktop_code_view::start_card::StartCard;
impl Workspace {
    pub(super) fn prepare_cards(&mut self) {
        let (start, action) = self
            .code_session()
            .map(|session| {
                let target = |request: &String| ActionTarget {
                    session: session.id.clone(),
                    request: request.clone(),
                };
                (
                    session.start_choices.first().map(|choice| target(&choice.id)),
                    session.action_requests.first().map(|request| target(&request.id)),
                )
            })
            .unwrap_or_default();
        let View::Code(view) = &mut self.view else { return };
        let card = &mut view.start_card;
        if card.answer.target.as_deref() != start.as_ref() {
            card.problem = None;
            card.details = false;
            card.options = false;
        }
        card.answer.prepare(start);
        view.action_card.prepare(action);
    }

    pub(super) fn hide_cards(&mut self) {
        if let View::Code(view) = &mut self.view {
            view.start_card.answer.hide();
            view.action_card.hide();
        }
    }

    pub(super) fn finish_cards(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else { return };
        let presenting = self.code_state.card_input.presenting;
        let start = view.start_card.answer.finish(presenting, window, cx);
        let action = view.action_card.finish(presenting, window, cx);
        if !start
            && !action
            && view.start_card.answer.target.is_none()
            && view.action_card.target.is_none()
            && (view.start_card.answer.focus.contains_focused(window, cx)
                || view.action_card.focus.contains_focused(window, cx))
        {
            self.focus_composer(window, cx);
        }
    }

    /// The person's answer on the app action card: Approve runs the action, Decline refuses it.
    pub(super) fn answer_action_request(&mut self, target: &Rc<ActionTarget>, approve: bool, cx: &mut Context<Self>) {
        let Some(session) = self.code_session() else { return };
        let Some(request) = session.action_requests.first() else {
            return;
        };
        if session.id != target.session || !session.start_choices.is_empty() || request.id != target.request {
            return;
        }
        let Some(runs) = self.runs(&target.session) else { return };
        let mcp_request = (request.action == nexus_workbench::app_actions::mcp::ADD).then(|| request.clone());
        let View::Code(view) = &mut self.view else { return };
        if !view.action_card.send(target) {
            return;
        }
        let target = target.clone();
        let read = match (mcp_request, runs) {
            (Some(request), super::runs::Runs::Here(runner)) => {
                runner.answer_mcp_setup(target.session.clone(), request, approve)
            }
            (Some(_), super::runs::Runs::There(_)) => {
                view.action_card.sent(&target);
                return;
            }
            (None, runs) => runs.call(
                "wb_app_action_answer",
                serde_json::json!({ "threadId": target.session, "requestId": target.request, "approve": approve }),
            ),
        };
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = read
                .await
                .unwrap_or_else(|_| Err("The answer to the request was lost.".into()));
            let _ = this.update(cx, |this, cx| {
                // The request is gone once answered, even when its action failed: say why at the foot.
                if let Err(problem) = result {
                    this.show_notice(problem, None, nexus_desktop_core::notice::NOTICE, cx);
                }
                if let View::Code(view) = &mut this.view
                    && view.id == target.session
                {
                    view.action_card.sent(&target);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn answer_session_start(
        &mut self,
        target: &Rc<ActionTarget>,
        choice: &'static str,
        remember: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.code_session() else { return };
        let Some(request) = session.start_choices.first() else {
            return;
        };
        if session.id != target.session || request.id != target.request {
            return;
        }
        if remember && (!request.can_remember || (choice == "here" && request.cross_project)) {
            return;
        }
        let id = session.id.clone();
        let request = request.id.clone();
        let Some(runs) = self.runs(&id) else { return };
        let View::Code(view) = &mut self.view else { return };
        if !view.start_card.answer.send(target) {
            return;
        }
        let target = target.clone();
        view.start_card.problem = None;
        let read = runs.call(
            "wb_session_start_answer",
            serde_json::json!({
                "threadId": id, "requestId": request, "choice": choice, "remember": remember
            }),
        );
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = read
                .await
                .unwrap_or_else(|_| Err("The session choice's answer was lost.".into()));
            let _ = this.update(cx, |this, cx| {
                let View::Code(view) = &mut this.view else { return };
                if view.id != id {
                    return;
                }
                // Keep the controls locked after success until the summary removes this request.
                if let Err(problem) = result
                    && view.start_card.answer.sent(&target)
                {
                    view.start_card.problem = Some(problem.into());
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_session_start(
        &self,
        view: &super::code_view::CodeView,
        choice: &StartChoice,
        count: usize,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = &view.start_card;
        let sending = state.answer.sending();
        let Some(target) = state.answer.render_target(&choice.id) else {
            return div().into_any_element();
        };
        let answer = |button, choice, remember| {
            let target = target.clone();
            state.answer.bind(
                button,
                cx.listener(move |this, _, _, cx| {
                    if !sending {
                        this.answer_session_start(&target, choice, remember, cx);
                    }
                }),
            )
        };
        let key = target.clone();
        let mode = MODES
            .iter()
            .find(|(m, _, _)| *m == choice.permission_mode)
            .map(|(_, label, _)| *label)
            .unwrap_or("Ask first");
        card(palette)
            .id(SharedString::from(format!(
                "session-start-{}-{}-{sending}",
                target.session, target.request
            )))
            .track_focus(&state.answer.focus)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if let Some(choice) = this.code_state.card_input.answer(event, cx)
                    && !sending
                {
                    this.answer_session_start(&key, if choice == Preference::New { "new" } else { "here" }, false, cx);
                }
            }))
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(div().flex_1().child(card_head(
                        Lucide::GitBranch,
                        "Start this in its own session?".into(),
                        palette,
                    )))
                    .when(count > 1, |row| row.child(format!("{count} requests")))
                    .child(answer(
                        answer_button("start-dismiss", "×", false, !sending, palette),
                        "here",
                        false,
                    )),
            )
            .child(div().font_weight(FontWeight::MEDIUM).child(choice.title.clone()))
            .child(div().text_color(palette.muted).child(format!(
                "{}{} · {} · {mode}",
                agent_name(choice.agent),
                choice.payer().map(|payer| format!(" on {payer}")).unwrap_or_default(),
                choice.model.as_deref().unwrap_or("Default model")
            )))
            .child(div().text_color(palette.muted).child(choice.place()))
            .child(
                answer_button("start-details", "Task details", false, !sending, palette).on_click(cx.listener(
                    |this, _, _, cx| {
                        if let View::Code(view) = &mut this.view {
                            view.start_card.details = !view.start_card.details;
                            cx.notify();
                        }
                    },
                )),
            )
            .when(state.details, |element| {
                element.child(
                    div()
                        .id("start-prompt")
                        .max_h(px(180.))
                        .overflow_y_scroll()
                        .child(choice.prompt.clone()),
                )
            })
            .child(
                answer_button("start-options", "Don’t ask again ▾", false, !sending, palette).on_click(cx.listener(
                    |this, _, _, cx| {
                        if let View::Code(view) = &mut this.view {
                            view.start_card.options = !view.start_card.options;
                            cx.notify();
                        }
                    },
                )),
            )
            .when(state.options, |element| {
                element.child(
                    v_flex()
                        .gap(px(4.))
                        .child(answer(
                            answer_button(
                                "start-always-new",
                                "Always start a new session",
                                false,
                                !sending && choice.can_remember,
                                palette,
                            ),
                            "new",
                            true,
                        ))
                        .when(!choice.cross_project, |element| {
                            element.child(answer(
                                answer_button(
                                    "start-always-here",
                                    "Always do it here",
                                    false,
                                    !sending && choice.can_remember,
                                    palette,
                                ),
                                "here",
                                true,
                            ))
                        })
                        .child(
                            answer_button("start-settings", "Settings", false, !sending, palette).on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.open_settings(
                                        super::SettingsSection::Page(crate::pages::PageId::Subsessions),
                                        window,
                                        cx,
                                    )
                                }),
                            ),
                        ),
                )
            })
            .child(
                h_flex()
                    .gap(px(8.))
                    .justify_end()
                    .child(answer(
                        answer_button("start-here", "Do it here  Esc", false, !sending, palette),
                        "here",
                        false,
                    ))
                    .child(answer(
                        answer_button(
                            "start-new",
                            if sending {
                                "Saving…"
                            } else {
                                "New session  Ctrl/⌘↵"
                            },
                            true,
                            !sending,
                            palette,
                        ),
                        "new",
                        false,
                    )),
            )
            .when_some(state.problem.clone(), |element, problem| {
                element.child(div().text_color(palette.destructive).child(problem))
            })
            .into_any_element()
    }
}
