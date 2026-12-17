//! "Restart with N agents running?" before an update installs. The prompt is its own view (`RestartPrompt`). It owns a
//! snapshot of the agents the restart would stop, taken by the window when the prompt opens, so it never reads the
//! window's projects or the runner while it draws. It tells the window with a `RestartEvent`. Only the sessions in the
//! snapshot go with "Stop agents & restart", so an agent that started after the prompt opened is never stopped
//! without a new question.

use crate::workspace::glass::FloatingGround;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::update_restart::Session;

use super::Workspace;
use crate::pages::ui;
use crate::update_recovery::Recovery;

/// One agent the restart would stop, as the prompt shows it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct RestartAgent {
    pub(super) session: Session,
    /// The session's title when the prompt opened, or "Saved agent".
    pub(super) title: String,
}

/// What the prompt asks of its window.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum RestartEvent {
    /// "Stop agents & restart": install the update, stopping only these sessions. The window answers with `close` or
    /// `failed`.
    Restart { confirmed: Vec<Session> },
    /// Cancel, Esc, or Enter on anything but "Stop agents & restart".
    Cancel,
}

impl EventEmitter<RestartEvent> for RestartPrompt {}

struct Open {
    agents: Vec<RestartAgent>,
    error: Option<String>,
}

/// The prompt: closed until the window asks, then the snapshot and the last failure.
pub struct RestartPrompt {
    open: Option<Open>,
    /// Cancel, then "Stop agents & restart", for Tab and Enter.
    controls: [FocusHandle; 2],
}

impl RestartPrompt {
    /// The window's prompt. Its events reach `on_restart_event`.
    pub(super) fn mount(
        subscriptions: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Entity<Self> {
        let prompt = cx.new(Self::new);
        subscriptions.push(
            cx.subscribe_in(&prompt, window, |this, _, event: &RestartEvent, window, cx| {
                this.on_restart_event(event.clone(), window, cx)
            }),
        );
        prompt
    }

    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            open: None,
            controls: [cx.focus_handle(), cx.focus_handle()],
        }
    }

    #[cfg(test)]
    pub(super) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Open on `agents`, the snapshot taken now.
    pub(super) fn ask(&mut self, agents: Vec<RestartAgent>, cx: &mut Context<Self>) {
        self.open = Some(Open { agents, error: None });
        cx.notify();
    }

    /// The install did not start. A fresh snapshot replaces the old one when the window could take it, because a
    /// newly active session is never covered by an older confirmation.
    pub(super) fn failed(&mut self, agents: Option<Vec<RestartAgent>>, error: String, cx: &mut Context<Self>) {
        let Some(open) = self.open.as_mut() else {
            return;
        };
        if let Some(agents) = agents {
            open.agents = agents;
        }
        open.error = Some(error);
        cx.notify();
    }

    pub(super) fn close(&mut self, cx: &mut Context<Self>) {
        if self.open.take().is_some() {
            cx.notify();
        }
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.open.as_ref() else {
            return;
        };
        let confirmed = open.agents.iter().map(|agent| agent.session.clone()).collect();
        cx.emit(RestartEvent::Restart { confirmed });
    }

    /// Keep the prompt's keys from reaching agents or window shortcuts. Enter defaults to Cancel, never stopping work.
    /// False when the prompt is closed.
    pub(super) fn key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.open.is_none() {
            return false;
        }
        let focused = self.controls.iter().position(|focus| focus.is_focused(window));
        if key.key == "escape" {
            cx.emit(RestartEvent::Cancel);
        } else if key.key == "tab" {
            let len = self.controls.len();
            let next = focused.map_or(0, |at| {
                if key.modifiers.shift {
                    (at + len - 1) % len
                } else {
                    (at + 1) % len
                }
            });
            self.controls[next].focus(window, cx);
        } else if key.key == "enter" || key.key == "space" {
            if focused == Some(1) {
                self.confirm(cx);
            } else {
                cx.emit(RestartEvent::Cancel);
            }
        }
        true
    }
}

impl Render for RestartPrompt {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(open) = self.open.as_ref() else {
            return div().into_any_element();
        };
        // The workspace sets the window's colours before its children draw (`pages::Theme`).
        let palette = crate::pages::palette(cx);
        let count = open.agents.len();
        let mut names = v_flex()
            .id("update-restart-agents")
            .max_h(px(200.))
            .overflow_y_scroll()
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(10.))
            .bg(palette.hover);
        for agent in &open.agents {
            names = names.child(div().text_size(px(13.)).child(agent.title.clone()));
        }
        let mut card = v_flex()
            .id("update-restart-dialog")
            .occlude()
            .w(px(520.))
            .max_w(relative(0.94))
            .p(px(24.))
            .gap(px(16.))
            .rounded(px(16.))
            .floating_ground(16., palette.pop, false, &palette)
            .text_color(palette.foreground)
            .shadow(palette.pop_shadow(palette.border))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().text_size(px(22.)).child(format!(
                "Restart with {count} {} running?",
                if count == 1 { "agent" } else { "agents" }
            )))
            .child(
                div()
                    .text_size(px(14.))
                    .text_color(palette.muted)
                    .child("These agents will stop while Nexus restarts. Your sessions and files will stay here."),
            )
            .child(div().text_size(px(13.)).text_color(palette.muted).child(
                "When Nexus opens, choose Continue all to resume them. Agents on servers and in the background \
                 service keep running.",
            ))
            .child(names)
            .child(
                h_flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        ui::button("update-restart-cancel", "Cancel", palette)
                            .track_focus(&self.controls[0])
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(RestartEvent::Cancel))),
                    )
                    .child(
                        ui::primary_button("update-restart-confirm", "Stop agents & restart", palette)
                            .track_focus(&self.controls[1])
                            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                    ),
            );
        let error = open
            .error
            .clone()
            .or_else(|| cx.try_global::<Recovery>().and_then(|recovery| recovery.error.clone()));
        if let Some(error) = error {
            card = card.child(div().text_size(px(13.)).text_color(palette.destructive).child(error));
        }
        deferred(
            div()
                .absolute()
                .inset_0()
                .size_full()
                .occlude()
                .bg(palette.scrim)
                .flex()
                .items_center()
                .justify_center()
                .child(card),
        )
        .with_priority(4)
        .into_any_element()
    }
}

#[cfg(test)]
#[path = "restart_prompt_tests.rs"]
mod tests;
