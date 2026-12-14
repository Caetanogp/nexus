//! The form under the Changes tab's commit box when git has no name or email (`git::NO_IDENTITY`): two fields that
//! save the values with `git config --global`, the place git's own message points to, then commit again.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::git;

use super::changes::Changes;
use super::field_fill;
use crate::pages::ui;
use crate::palette::Palette;

/// The open form: the two fields, and the save while it runs.
pub struct IdentityForm {
    name: Entity<InputState>,
    email: Entity<InputState>,
    saving: bool,
    error: Option<SharedString>,
    _save: Option<Task<()>>,
    _enter: [Subscription; 2],
}

impl IdentityForm {
    /// A form with the keyboard in its name field. Enter in either field saves.
    pub fn new(window: &mut Window, cx: &mut Context<Changes>) -> IdentityForm {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Your name"));
        let email = cx.new(|cx| InputState::new(window, cx).placeholder("you@example.com"));
        let enter = |input: &Entity<InputState>, cx: &mut Context<Changes>| {
            cx.subscribe_in(input, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.save_identity(cx);
                }
            })
        };
        let _enter = [enter(&name, cx), enter(&email, cx)];
        name.update(cx, |state, cx| state.focus(window, cx));
        IdentityForm {
            name,
            email,
            saving: false,
            error: None,
            _save: None,
            _enter,
        }
    }

    /// Save both values off the UI thread. `done` runs with the result once git has answered.
    pub fn save(
        &mut self,
        cx: &mut Context<Changes>,
        done: impl FnOnce(&mut Changes, Result<(), String>, &mut Context<Changes>) + 'static,
    ) {
        if self.saving {
            return;
        }
        let (name, email) = (
            self.name.read(cx).value().to_string(),
            self.email.read(cx).value().to_string(),
        );
        self.saving = true;
        self.error = None;
        let saved = cx
            .background_executor()
            .spawn(async move { git::set_identity(&name, &email) });
        self._save = Some(cx.spawn(async move |this, cx| {
            let saved = saved.await;
            let _ = this.update(cx, |this, cx| done(this, saved, cx));
        }));
        cx.notify();
    }

    /// The save failed: the form stays, with git's reason or the missing value under it.
    pub fn failed(&mut self, error: String) {
        self.saving = false;
        self.error = Some(error.into());
    }

    pub fn render(&self, palette: Palette, cx: &mut Context<Changes>) -> Div {
        let field = |input: &Entity<InputState>| {
            div()
                .h(px(30.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(8.))
                .bg(field_fill(palette))
                .text_size(px(13.))
                .child(Input::new(input).appearance(false))
        };
        v_flex()
            .gap(px(8.))
            .child(ui::field("Name", field(&self.name), palette))
            .child(ui::field("Email", field(&self.email), palette))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .child("Saved for every repository on this computer (git config --global)."),
            )
            .when_some(self.error.clone(), |form, error| {
                form.child(div().text_size(px(12.)).text_color(palette.destructive).child(error))
            })
            .child(
                h_flex()
                    .gap(px(8.))
                    .justify_end()
                    .child(
                        ui::ghost_button("git-identity-cancel", "Cancel", palette)
                            .on_click(cx.listener(|this, _, _, cx| this.close_identity(cx))),
                    )
                    .child(
                        ui::primary_button(
                            "git-identity-save",
                            if self.saving { "Saving…" } else { "Save and commit" },
                            palette,
                        )
                        .when(self.saving, |button| button.opacity(0.4))
                        .on_click(cx.listener(|this, _, _, cx| this.save_identity(cx))),
                    ),
            )
    }
}
