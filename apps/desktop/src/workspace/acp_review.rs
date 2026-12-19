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
use crate::windows::acp_review::{CardContent, Decision};

type Submit = fn(Uuid, EntityId, WindowId, Decision, &App) -> bool;

pub(crate) struct ReviewCard {
    submit: Submit,
    id: Uuid,
    content: CardContent,
    action: ActionCard,
    keys: ApprovalKeys,
    frame: CardInput,
    presented: bool,
}

impl ReviewCard {
    pub(crate) fn new(id: Uuid, content: CardContent, frame: CardInput, cx: &mut App) -> Self {
        let mut action = ActionCard::new(cx);
        action.prepare(Some(ActionTarget {
            session: content.origin.clone().unwrap_or_default(),
            request: content.request.id.clone(),
        }));
        Self {
            submit: crate::windows::acp_review::answer,
            id,
            content,
            action,
            keys: ApprovalKeys::new(cx),
            frame,
            presented: false,
        }
    }

    pub(crate) fn rearm_keys(&mut self) {
        self.keys.shown();
    }

    fn answer(&mut self, target: &Rc<ActionTarget>, decision: Decision, window: &Window, cx: &mut Context<Self>) {
        if self.action.send(target) {
            if !(self.submit)(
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
        } else if self.action.focus.is_focused(window) {
            Focus::Card
        } else {
            Focus::Field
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
            let fresh = self.frame.take_fresh(event);
            if answer == KeyAnswer::Allow && fresh {
                self.answer(target, Decision::Approve, window, cx);
            }
        }
    }
}

impl Render for ReviewCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        self.action
            .finish_with_focus(self.frame.presenting(), false, window, cx);
        if self.frame.presenting() && !self.presented {
            self.presented = true;
            self.keys.shown();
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
        View::Chat
        | View::NewCode
        | View::Library
        | View::Inbox
        | View::TeamSessions
        | View::Docs
        | View::Issues
        | View::Settings(_)
        | View::Models
        | View::Page(_)
        | View::Pull(_)
        | View::Resources(_)
        | View::Bot(_) => None,
    }
}

#[derive(Default)]
struct Dock<'a> {
    session: Option<&'a str>,
    center_shown: bool,
    local_runner: bool,
    agent_view: bool,
    agent_switch: bool,
    editing: bool,
    ide: bool,
    session_start: bool,
    action: bool,
    secret: bool,
    tool_approval: bool,
}

fn use_dock(dock: Dock<'_>, origin: Option<&str>, ready: bool) -> bool {
    ready
        && protects_session(dock.session, origin)
        && dock.center_shown
        && dock.local_runner
        && !dock.agent_view
        && !dock.agent_switch
        && !dock.editing
        && !dock.ide
        && !dock.session_start
        && !dock.action
        && !dock.secret
        && !dock.tool_approval
}

impl<'a> Dock<'a> {
    fn for_workspace(workspace: &'a Workspace, center_shown: bool) -> Self {
        let View::Code(view) = &workspace.view else {
            return Self::default();
        };
        let session = workspace.code_session();
        Self {
            session: Some(&view.id),
            center_shown,
            local_runner: workspace.runner.is_some(),
            agent_view: workspace.agent_view_open(),
            agent_switch: view.agent_switch.is_some(),
            editing: view.editing.is_some(),
            ide: workspace.ide_active(),
            session_start: session.is_some_and(|session| !session.start_choices.is_empty()),
            action: session.is_some_and(|session| !session.action_requests.is_empty()),
            secret: workspace.open_secret_request().is_some(),
            tool_approval: matches!(
                crate::code::pending_approval(&view.blocks),
                Some(crate::code::Block::Approval { .. })
            ),
        }
    }
}

pub(super) fn dock_card(workspace: &Workspace, cx: &App) -> Option<Entity<ReviewCard>> {
    let (card, content) = crate::windows::acp_review::card(workspace.window_handle.window_id(), cx)?;
    use_dock(
        Dock::for_workspace(workspace, true),
        content.origin.as_deref(),
        content.in_dock(),
    )
    .then_some(card)
}

pub(super) fn window_card(workspace: &Workspace, center_shown: bool, cx: &App) -> Option<Entity<ReviewCard>> {
    let (card, content) = crate::windows::acp_review::card(workspace.window_handle.window_id(), cx)?;
    (!use_dock(
        Dock::for_workspace(workspace, center_shown),
        content.origin.as_deref(),
        content.in_dock(),
    ))
    .then_some(card)
}

pub(super) fn protects_turn(workspace: &Workspace, cx: &App) -> bool {
    crate::windows::acp_review::card(workspace.window_handle.window_id(), cx)
        .is_some_and(|(_, content)| protects_session(session(workspace), content.origin.as_deref()))
}

fn protects_session(session: Option<&str>, origin: Option<&str>) -> bool {
    session.is_some() && session == origin
}

pub(crate) fn input(workspace: &Workspace) -> CardInput {
    workspace.code_state.card_input.clone()
}

#[cfg(test)]
#[path = "acp_review_tests.rs"]
mod tests;
