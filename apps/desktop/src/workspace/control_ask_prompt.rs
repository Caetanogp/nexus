//! "Allow Chrome on macOS to control this computer?" (`nexus_workbench::session_sync::control_ask`): asked by the app
//! itself when one of the person's devices without a grant here tries to control this computer. Only a yes here lets
//! it in. "Don't allow" keeps it out for a day; closing the window's question leaves it in Settings › Devices.

use std::collections::HashSet;
use std::time::Duration;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::session_sync::control::{CONTROL_ASK_DETAIL, ControlAsk, Settings};
use nexus_workbench::session_sync::control_ask::ControllerAnswer;

use crate::pages::ui;

/// How often the question looks for a new request while a Nexus window has the focus.
const LOOK: Duration = Duration::from_secs(3);
/// How often one read looks for the code runner's answer.
const ANSWER_POLL: Duration = Duration::from_millis(50);

/// The request the app asks about now: the newest one the person has not put off in this run.
fn next_ask(settings: &Settings, put_off: &HashSet<String>) -> Option<ControlAsk> {
    settings
        .asks
        .iter()
        .find(|ask| !put_off.contains(&ask.device_id))
        .cloned()
}

/// The question, as its own view.
#[derive(Default)]
pub struct ControlAskPrompt {
    ask: Option<ControlAsk>,
    /// The requests the person closed with "Later" in this run: Settings › Devices still lists them.
    put_off: HashSet<String>,
    projects: Option<nexus_desktop_sessions::code_run::Projects>,
    busy: bool,
    problem: Option<SharedString>,
    watching: bool,
}

impl ControlAskPrompt {
    /// Looks for requests while the app runs, at [`LOOK`] while a window has the focus.
    pub(super) fn watch(
        &mut self,
        projects: Option<nexus_desktop_sessions::code_run::Projects>,
        cx: &mut Context<Self>,
    ) {
        let Some(projects) = projects else {
            return;
        };
        self.projects = Some(projects.clone());
        if self.watching {
            return;
        }
        self.watching = true;
        cx.spawn(async move |prompt, cx| {
            loop {
                let mut answer = projects.code_control();
                let read = loop {
                    match answer.try_recv() {
                        Ok(Some(read)) => break read,
                        Ok(None) => cx.background_executor().timer(ANSWER_POLL).await,
                        Err(_) => break Err(String::new()),
                    }
                };
                let alive = prompt.update(cx, |prompt, cx| {
                    let Ok(settings) = read else { return };
                    if prompt.busy {
                        return;
                    }
                    let next = next_ask(&settings, &prompt.put_off);
                    if next != prompt.ask {
                        prompt.ask = next;
                        prompt.problem = None;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
                let wait = nexus_desktop_services::wakeups::pace(LOOK, cx);
                cx.background_executor().timer(wait).await;
            }
        })
        .detach();
    }

    fn later(&mut self, cx: &mut Context<Self>) {
        if let Some(ask) = self.ask.take() {
            self.put_off.insert(ask.device_id);
        }
        cx.notify();
    }

    fn answer(&mut self, answer: ControllerAnswer, cx: &mut Context<Self>) {
        let (Some(projects), Some(ask)) = (self.projects.clone(), self.ask.clone()) else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        self.problem = None;
        let request = projects.answer_controller(ask.device_id, answer);
        cx.spawn(async move |this, cx| {
            let answer = request
                .await
                .unwrap_or_else(|_| Err("Code sessions did not answer.".into()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match answer {
                    Ok(settings) => this.ask = next_ask(&settings, &this.put_off),
                    Err(error) => this.problem = Some(error.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for ControlAskPrompt {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(ask) = self.ask.clone() else {
            return div().into_any_element();
        };
        let palette = crate::pages::palette(cx);
        let allow = if self.busy {
            ui::disabled_button("control-ask-allow", "Allow", palette)
        } else {
            ui::primary_button("control-ask-allow", "Allow", palette)
                .on_click(cx.listener(|this, _, _, cx| this.answer(ControllerAnswer::Allow, cx)))
        };
        let dialog = v_flex()
            .id("control-ask-prompt")
            .occlude()
            .w(px(460.))
            .max_w(relative(0.94))
            .p(px(20.))
            .gap(px(12.))
            .rounded(px(14.))
            .bg(palette.pop)
            .shadow(palette.pop_shadow(palette.border))
            .text_color(palette.foreground)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.strong)
                    .child(ask.title()),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(palette.muted)
                    .child(CONTROL_ASK_DETAIL),
            )
            .when_some(self.problem.clone(), |dialog, problem| {
                dialog.child(div().text_size(px(12.)).text_color(palette.destructive).child(problem))
            })
            .child(
                h_flex()
                    .gap(px(8.))
                    .justify_end()
                    .child(
                        ui::ghost_button("control-ask-later", "Later", palette)
                            .on_click(cx.listener(|this, _, _, cx| this.later(cx))),
                    )
                    .child(
                        ui::ghost_button("control-ask-decline", "Don't allow", palette)
                            .on_click(cx.listener(|this, _, _, cx| this.answer(ControllerAnswer::Decline, cx))),
                    )
                    .child(allow),
            );
        deferred(
            div()
                .id("control-ask-overlay")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .bg(palette.scrim)
                .flex()
                .items_center()
                .justify_center()
                .child(dialog),
        )
        .with_priority(3)
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{ControlAsk, HashSet, Settings, next_ask};

    fn ask(id: &str) -> ControlAsk {
        ControlAsk {
            device_id: id.into(),
            name: None,
            browser: true,
            asked_at: 1,
        }
    }

    #[test]
    fn the_app_asks_about_the_newest_request_the_person_did_not_put_off() {
        let settings = Settings {
            asks: vec![ask("dev_new"), ask("dev_old")],
            ..Settings::default()
        };
        assert_eq!(next_ask(&settings, &HashSet::new()), Some(ask("dev_new")));
        let later = HashSet::from(["dev_new".to_string()]);
        assert_eq!(
            next_ask(&settings, &later),
            Some(ask("dev_old")),
            "Later moves on to the next"
        );
        assert_eq!(next_ask(&Settings::default(), &HashSet::new()), None);
    }
}
