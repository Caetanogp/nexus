//! An agent's request for a secret, in its session's dock in place of the composer (the Nexus app's
//! `secret-request-card.tsx`): what the secret is and why, a password field, Decline and Provide.
//!
//! The value stays in the card's masked field until Provide hands it to the runner, which writes it to a private file
//! and gives the agent only the path. It never enters the transcript, a draft, the notification or a log. Decline ends
//! the request with no file. The field empties after either answer, and when the card changes to another request.
//!
//! The app makes the field and listens to it, and sends the answer to the runner (`workspace/secret_card.rs`).

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_mcp::secret_request::SecretRequest;
use nexus_desktop_ui::card_buttons::{answer_button, card, card_head};
use nexus_desktop_ui::palette::Palette;

/// Decline (`false`) or Provide (`true`), from the card's buttons.
pub type OnAnswer = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// The card's state, kept with the open session's dock.
pub struct SecretCard {
    /// The password field.
    field: Entity<InputState>,
    /// The request the field was typed for.
    for_id: Option<String>,
    sending: bool,
    problem: Option<SharedString>,
}

impl SecretCard {
    /// A card around its masked field. The app makes the field, so it can listen to Enter and typing.
    pub fn new(field: Entity<InputState>) -> SecretCard {
        SecretCard {
            field,
            for_id: None,
            sending: false,
            problem: None,
        }
    }

    /// Follow the open request: a new one starts with an empty field, which takes the focus. True when it changed.
    pub fn follow(&mut self, request: Option<String>, window: &mut Window, cx: &mut App) -> bool {
        if self.for_id == request {
            return false;
        }
        self.for_id = request.clone();
        self.sending = false;
        self.problem = None;
        self.field.update(cx, |state, cx| {
            state.set_value("", window, cx);
            if request.is_some() {
                state.focus(window, cx);
            }
        });
        true
    }

    /// Start an answer: `None` when one is on its way, or Provide has nothing typed; else the value to send
    /// (`None` inside for Decline).
    pub fn begin(&mut self, provide: bool, cx: &App) -> Option<Option<String>> {
        let value = self.field.read(cx).value().to_string();
        if self.sending || (provide && value.is_empty()) {
            return None;
        }
        self.sending = true;
        self.problem = None;
        Some(provide.then_some(value))
    }

    /// The runner answered: the field empties, or the card says why it failed.
    pub fn landed(&mut self, result: Result<(), String>, window: &mut Window, cx: &mut App) {
        self.sending = false;
        match result {
            Ok(()) => self.field.update(cx, |state, cx| state.set_value("", window, cx)),
            Err(error) => self.problem = Some(error.into()),
        }
    }

    /// The card: `name` is the agent that asks.
    pub fn render(
        &self,
        name: &str,
        request: &SecretRequest,
        palette: Palette,
        on_answer: OnAnswer,
        cx: &App,
    ) -> AnyElement {
        let typed = !self.field.read(cx).value().is_empty();
        let sending = self.sending;
        let decline = on_answer.clone();
        card(palette)
            .child(card_head(
                Lucide::KeyRound,
                format!("{name} asks for a secret"),
                palette,
            ))
            .child(
                v_flex()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(request.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(palette.muted)
                            .child(request.reason.clone()),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .h(px(32.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.background)
                    .text_size(px(13.))
                    .child(Input::new(&self.field).appearance(false).disabled(sending)),
            )
            .child(div().text_size(px(12.5)).text_color(palette.faint).child(
                "The agent gets a private file that holds it, never the value. The file is deleted when the agent \
                 stops, or after 15 minutes.",
            ))
            .when_some(self.problem.clone(), |card, problem| {
                card.child(div().text_size(px(13.)).text_color(palette.destructive).child(problem))
            })
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.5))
                            .text_color(palette.faint)
                            .child("This agent is waiting for your answer."),
                    )
                    .child(
                        answer_button("secret-decline", "Decline", false, !sending, palette)
                            .on_click(move |_, window, cx| decline(false, window, cx)),
                    )
                    .child(
                        answer_button(
                            "secret-provide",
                            if sending { "Providing…" } else { "Provide" },
                            true,
                            typed && !sending,
                            palette,
                        )
                        .on_click(move |_, window, cx| on_answer(true, window, cx)),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
#[path = "secret_card_tests.rs"]
mod tests;
