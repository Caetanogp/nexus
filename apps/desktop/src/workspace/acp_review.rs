//! ACP review presentation in the shared action card.

use std::rc::Rc;

use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use uuid::Uuid;

use super::action_card::{ActionCard, ActionTarget, render_action_card};
use super::approval_keys::{ApprovalKeys, Focus, KeyAnswer, answer_key};
use super::card_input::CardInput;
use super::code_dock::answer_button;
use super::{View, Workspace};
use crate::windows::acp_review::{CardContent, Decision, Placement};

pub(crate) struct ReviewCard {
    id: Uuid,
    content: CardContent,
    action: ActionCard,
    keys: ApprovalKeys,
    frame: CardInput,
    presented: bool,
}

impl ReviewCard {
    pub(crate) fn new(id: Uuid, content: CardContent, window: &Window, cx: &mut App) -> Self {
        let mut action = ActionCard::new(cx);
        action.prepare(Some(ActionTarget {
            session: content.origin.clone().unwrap_or_default(),
            request: content.request.id.clone(),
        }));
        Self {
            id,
            content,
            action,
            keys: ApprovalKeys::new(cx),
            frame: CardInput::new(window),
            presented: false,
        }
    }

    fn answer(&mut self, target: &Rc<ActionTarget>, decision: Decision, window: &Window, cx: &mut Context<Self>) {
        if self.action.send(target) {
            if !crate::windows::acp_review::answer(
                self.id,
                cx.entity_id(),
                window.window_handle().window_id(),
                decision,
                cx,
            ) {
                self.action.sent(target);
            }
            cx.notify();
        }
    }

    fn key(&mut self, target: &Rc<ActionTarget>, event: &KeyDownEvent, window: &Window, cx: &mut Context<Self>) {
        let focus = if self.keys.allow.is_focused(window) {
            Focus::Allow
        } else {
            Focus::Card
        };
        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.platform || modifiers.alt || modifiers.shift {
            return;
        }
        if let Some(answer) = answer_key(
            &event.keystroke.key,
            focus,
            self.keys.arming(std::time::Instant::now()),
            false,
        ) {
            cx.stop_propagation();
            if answer == KeyAnswer::Allow && !event.is_held {
                self.answer(target, Decision::Approve, window, cx);
            }
        }
    }
}

impl Render for ReviewCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.frame.begin_draw(window);
        let palette = cx.global::<crate::pages::Theme>().0;
        let action = &self.action;
        let Some(target) = action.render_target(&self.content.request.id).cloned() else {
            return div().into_any_element();
        };
        let key_target = target.clone();
        let mut buttons = h_flex().justify_end().gap_2();
        for &(label, decision) in self.content.actions() {
            let button_target = target.clone();
            let primary = matches!(decision, Decision::Approve);
            let id = match decision {
                Decision::Approve => "acp-approve",
                Decision::Decline => "acp-decline",
                Decision::Retry => "acp-retry",
            };
            let enabled = !action.sending();
            let button = answer_button(id, label, primary, enabled, palette)
                .when(enabled, |button| {
                    crate::ui::card_buttons::focusable_control(button, palette.focus_ring)
                })
                .when(primary, |button| button.track_focus(&self.keys.allow));
            buttons = buttons.child(action.bind(
                button,
                cx.listener(move |this, event, window, cx| {
                    // The approve key uses the shared arming rule, including Space.
                    if !primary || matches!(event, ClickEvent::Mouse(_)) {
                        this.answer(&button_target, decision, window, cx);
                    }
                }),
            ));
        }
        let built = render_action_card(action, &target, &self.content.request, 1, palette)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                this.key(&key_target, event, window, cx);
            }))
            .child(buttons)
            .into_any_element();
        self.action.finish_with_focus(self.frame.presenting, false, window, cx);
        if self.frame.presenting && !self.presented {
            self.presented = true;
            self.keys.shown();
            if self.keys.take_due() == Some(false) && self.content.approvable() {
                self.keys.allow.focus(window, cx);
            }
        }
        built
    }
}

pub(crate) fn identity(workspace: &Workspace, cx: &App) -> Option<crate::windows::retention::Identity> {
    workspace.current_identity(workspace.org_scope.account(cx)?)
}

pub(crate) fn session(workspace: &Workspace) -> Option<&str> {
    match &workspace.view {
        View::Code(view) => Some(&view.id),
        _ => None,
    }
}

pub(super) fn shown(workspace: &Workspace, cx: &App) -> bool {
    card(workspace, Placement::Dock, cx).is_some() || card(workspace, Placement::Window, cx).is_some()
}

pub(super) fn card(workspace: &Workspace, placement: Placement, cx: &App) -> Option<Entity<ReviewCard>> {
    crate::windows::acp_review::card(workspace.window_handle.window_id(), placement, cx)
}
