//! An agent's request for a secret, in its session's dock in place of the composer. The card's state and drawing are
//! `nexus_desktop_code_view::secret_card`; this file makes its field, follows the open request and sends the answer
//! to the runner (`code_run/secret_request.rs`).

use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use nexus_desktop_mcp::secret_request::SecretRequest;

pub(super) use nexus_desktop_code_view::secret_card::SecretCard;

use super::code_dock::agent_name;
use super::{View, Workspace};
use crate::palette::Palette;

/// The card around a masked field, and the field's subscription: Enter provides it, typing turns Provide on.
pub(super) fn new_card(window: &mut Window, cx: &mut Context<Workspace>) -> (SecretCard, Subscription) {
    let field = cx.new(|cx| {
        InputState::new(window, cx)
            .masked(true)
            .placeholder("Paste the secret…")
    });
    let subscription = cx.subscribe_in(
        &field,
        window,
        |this: &mut Workspace, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.answer_secret(true, window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        },
    );
    (SecretCard::new(field), subscription)
}

impl Workspace {
    /// The open session's request for a secret, while this build runs its agent.
    pub(super) fn open_secret_request(&self) -> Option<SecretRequest> {
        let View::Code(view) = &self.view else {
            return None;
        };
        self.runner.as_ref()?.secret_request(&view.id)
    }

    /// The card follows the open session's request: a new one starts with an empty field, which takes the focus.
    pub(super) fn follow_secret_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let request = self.open_secret_request().map(|request| request.id);
        let View::Code(view) = &mut self.view else {
            return;
        };
        if view.dock.secret.follow(request, window, cx) {
            cx.notify();
        }
    }

    /// Provide the value typed (`provide`), or decline.
    fn answer_secret(&mut self, provide: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self.open_secret_request() else {
            return;
        };
        let (View::Code(view), Some(runner)) = (&mut self.view, &self.runner) else {
            return;
        };
        let Some(value) = view.dock.secret.begin(provide, cx) else {
            return;
        };
        let answered = runner.answer_secret(request.id, value);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = answered
                .await
                .unwrap_or_else(|_| Err("Nexus stopped running Code sessions here.".into()));
            let _ = this.update_in(cx, |this, window, cx| {
                let View::Code(view) = &mut this.view else {
                    return;
                };
                view.dock.secret.landed(result, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_secret_card(
        &self,
        view: &super::code_view::CodeView,
        request: &SecretRequest,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = self
            .code_session()
            .map(|session| agent_name(session.agent))
            .unwrap_or("The agent");
        let this = cx.weak_entity();
        let on_answer = Rc::new(move |provide: bool, window: &mut Window, cx: &mut App| {
            if let Some(this) = this.upgrade() {
                this.update(cx, |this, cx| this.answer_secret(provide, window, cx));
            }
        });
        view.dock.secret.render(name, request, palette, on_answer, cx)
    }
}
