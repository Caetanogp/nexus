//! The pending linked-session decision, before other dock questions.
use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_code_view::action_card::MISSED;
use nexus_desktop_code_view::start_card::{RunsOn, StartAnswer};
use nexus_desktop_new_session::chips::where_chip;
use nexus_workbench::session_choice::{Preference, StartChoice, StartPlace};

use super::action_card::ActionTarget;
use super::code_dock::{agent_name, answer_button, card, card_head, menu_layer};
use super::new_code::cloud_closed;
use super::{View, Workspace};
use crate::agents::modes::MODES;
use crate::code::THIS_COMPUTER;
use crate::machines::CLOUD;
use crate::motion;
use crate::palette::Palette;
use crate::ui::menu::{MenuTrigger as _, UNAVAILABLE, menu_box, menu_row_marked, menu_row_still_marked};

pub(super) use nexus_desktop_code_view::start_card::StartCard;

/// The hints of the card's "Runs on" rows (board P2 of the design).
const HERE_HINT: &str = "A worktree next to this session";
const CLOUD_HINT: &str = "A new machine of its own. It keeps going when this computer sleeps.";

/// The card's two menus, one open at a time.
#[derive(Clone, Copy)]
enum StartMenu {
    RunsOn,
    Options,
}

/// Under a card's answers after a click it dropped (`ActionCard::missed`).
pub(super) fn missed_line(palette: Palette) -> Div {
    div()
        .debug_selector(|| "card-missed".into())
        .text_color(palette.muted)
        .child(MISSED)
}

fn card_state(workspace: &Workspace) -> Option<&StartCard> {
    match &workspace.view {
        View::Code(view) => Some(&view.start_card),
        _ => None,
    }
}

fn toggle_menu(workspace: &mut Workspace, menu: StartMenu, cx: &mut Context<Workspace>) {
    if let View::Code(view) = &mut workspace.view {
        let card = &mut view.start_card;
        let (open, other) = match menu {
            StartMenu::RunsOn => (&mut card.runs_on_menu, &mut card.options),
            StartMenu::Options => (&mut card.options, &mut card.runs_on_menu),
        };
        *open = !*open;
        *other = false;
        cx.notify();
    }
}

fn close_menus(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
    if let View::Code(view) = &mut workspace.view {
        view.start_card.options = false;
        view.start_card.runs_on_menu = false;
        cx.notify();
    }
}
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
            card.reset();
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
        let presenting = self.code_state.card_input.presenting();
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

    fn answer_session_start(&mut self, target: &Rc<ActionTarget>, answer: StartAnswer, cx: &mut Context<Self>) {
        let Some(session) = self.code_session() else { return };
        let Some(request) = session.start_choices.first() else {
            return;
        };
        if session.id != target.session || request.id != target.request {
            return;
        }
        if answer.remember() && (!request.can_remember || (answer == StartAnswer::AlwaysHere && request.cross_project))
        {
            return;
        }
        let closed = cloud_closed(self.cloud_ui.account.as_ref());
        let View::Code(view) = &self.view else { return };
        let runs_on = view.start_card.runs_on(request, closed);
        if answer == StartAnswer::AlwaysNew(Some(StartPlace::Cloud))
            && runs_on.as_ref().is_some_and(|r| r.closed.is_some())
        {
            return;
        }
        let id = session.id.clone();
        let args = answer.args(&id, &request.id, runs_on.as_ref());
        let Some(runs) = self.runs(&id) else { return };
        let View::Code(view) = &mut self.view else { return };
        if !view.start_card.answer.send(target) {
            return;
        }
        let target = target.clone();
        view.start_card.problem = None;
        view.start_card.options = false;
        view.start_card.runs_on_menu = false;
        let read = runs.call("wb_session_start_answer", args);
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
        let runs_on = state.runs_on(choice, cloud_closed(self.cloud_ui.account.as_ref()));
        let runs_on_phase = motion::presence("start-runs-on-menu", state.runs_on_menu && runs_on.is_some(), cx);
        let options_phase = motion::presence("start-options-menu", state.options, cx);
        let answer = |button, answer: StartAnswer| {
            let target = target.clone();
            state.answer.bind(
                button,
                cx.listener(move |this, _, _, cx| {
                    if !sending {
                        this.answer_session_start(&target, answer, cx);
                    }
                }),
            )
        };
        let mark = |icon: Lucide| {
            Icon::new(icon)
                .size(px(14.))
                .text_color(palette.muted)
                .into_any_element()
        };

        // Runs on: the chip, its menu, and the line beside it (boards P1 to P3 of the design).
        let runs_on_row = runs_on.as_ref().map(|shown| {
            let open = state.runs_on_menu;
            let (icon, label) = match shown.picked {
                RunsOn::Here => (Lucide::Laptop, THIS_COMPUTER),
                RunsOn::Cloud => (Lucide::Cloud, CLOUD),
            };
            let chip = where_chip("start-runs-on", icon, label.into(), Some(open), false, false, palette).map(|chip| {
                if sending {
                    return chip;
                }
                chip.menu_trigger(
                    open,
                    cx,
                    |this| card_state(this).is_some_and(|card| card.runs_on_menu),
                    |this, _, cx| toggle_menu(this, StartMenu::RunsOn, cx),
                )
            });
            let pick = |place: RunsOn| {
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let View::Code(view) = &mut this.view {
                        view.start_card.picked = Some(place);
                    }
                    close_menus(this, cx);
                })
            };
            let cloud_row = match shown.closed {
                // Cloud can't start: the row stays, greyed and inert, with Gateway's reason as its hint.
                Some(reason) => menu_row_still_marked(
                    "start-runs-on-cloud-off",
                    CLOUD.into(),
                    Some(reason.into()),
                    mark(Lucide::Cloud),
                    palette,
                )
                .debug_selector(|| "start-runs-on-cloud-off".into())
                .opacity(UNAVAILABLE)
                .cursor_default()
                .on_click(|_, _, cx| cx.stop_propagation()),
                None => menu_row_marked(
                    "start-runs-on-cloud",
                    CLOUD.into(),
                    Some(CLOUD_HINT.into()),
                    shown.picked == RunsOn::Cloud,
                    Some(mark(Lucide::Cloud)),
                    palette,
                )
                .debug_selector(|| "start-runs-on-cloud".into())
                .on_click(pick(RunsOn::Cloud)),
            };
            h_flex()
                .gap(px(8.))
                .min_w_0()
                .text_color(palette.muted)
                .child(
                    div()
                        .relative()
                        .flex_none()
                        .child(chip)
                        .when_some(runs_on_phase, |frame, phase| {
                            let menu = menu_box("start-runs-on-menu", 300., palette)
                                .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| close_menus(this, cx)))
                                .child(
                                    menu_row_marked(
                                        "start-runs-on-here",
                                        THIS_COMPUTER.into(),
                                        Some(HERE_HINT.into()),
                                        shown.picked == RunsOn::Here,
                                        Some(mark(Lucide::Laptop)),
                                        palette,
                                    )
                                    .debug_selector(|| "start-runs-on-here".into())
                                    .on_click(pick(RunsOn::Here)),
                                )
                                .child(cloud_row);
                            frame.child(menu_layer(
                                phase.menu("start-runs-on-menu", 4., menu),
                                Anchor::BottomLeft,
                            ))
                        }),
                )
                .child(
                    div()
                        .debug_selector(|| "start-runs-on-line".into())
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(shown.line.clone()),
                )
                .into_any_element()
        });

        // Don't ask again: whether and where in one pick (board D1). Each pick answers this card too.
        let can_save = !sending && choice.can_remember;
        let always =
            |id: &'static str, icon: Lucide, label: &'static str, hint: Option<&'static str>, pick: StartAnswer| {
                let row = menu_row_marked(id, label.into(), hint.map(Into::into), false, Some(mark(icon)), palette)
                    .debug_selector(move || id.into());
                if can_save {
                    answer(row, pick).into_any_element()
                } else {
                    row.opacity(UNAVAILABLE).cursor_default().into_any_element()
                }
            };
        let mut always_rows = Vec::new();
        match &runs_on {
            Some(shown) => {
                always_rows.push(always(
                    "start-always-agent",
                    Lucide::GitBranch,
                    "Always start it, where the agent asks",
                    Some("This computer, or the cloud when the agent asks for it"),
                    StartAnswer::AlwaysNew(Some(StartPlace::Agent)),
                ));
                always_rows.push(always(
                    "start-always-local",
                    Lucide::Laptop,
                    "Always start it on this computer",
                    None,
                    StartAnswer::AlwaysNew(Some(StartPlace::Local)),
                ));
                always_rows.push(match shown.closed {
                    Some(reason) => menu_row_still_marked(
                        "start-always-cloud-off",
                        "Always start it in the cloud".into(),
                        Some(reason.into()),
                        mark(Lucide::Cloud),
                        palette,
                    )
                    .debug_selector(|| "start-always-cloud-off".into())
                    .opacity(UNAVAILABLE)
                    .cursor_default()
                    .into_any_element(),
                    None => always(
                        "start-always-cloud",
                        Lucide::Cloud,
                        "Always start it in the cloud",
                        None,
                        StartAnswer::AlwaysNew(Some(StartPlace::Cloud)),
                    ),
                });
            }
            // A card with no place to pick saves only whether.
            None => always_rows.push(always(
                "start-always-new",
                Lucide::GitBranch,
                "Always start a new session",
                None,
                StartAnswer::AlwaysNew(None),
            )),
        }
        if !choice.cross_project {
            always_rows.push(always(
                "start-always-here",
                Lucide::CornerDownRight,
                "Always do it here",
                None,
                StartAnswer::AlwaysHere,
            ));
        }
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
                    // Esc and Ctrl/⌘↵ answer the card while its menus are closed; with one open, they close it.
                    if card_state(this).is_some_and(|card| card.options || card.runs_on_menu) {
                        close_menus(this, cx);
                        return;
                    }
                    let answer = if choice == Preference::New {
                        StartAnswer::New
                    } else {
                        StartAnswer::Here
                    };
                    this.answer_session_start(&key, answer, cx);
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
                        StartAnswer::Here,
                    )),
            )
            .child(div().font_weight(FontWeight::MEDIUM).child(choice.title.clone()))
            .child(div().text_color(palette.muted).child(format!(
                "{}{} · {} · {mode}",
                agent_name(choice.agent),
                choice.payer().map(|payer| format!(" on {payer}")).unwrap_or_default(),
                choice.model.as_deref().unwrap_or("Default model")
            )))
            .child(match runs_on_row {
                Some(row) => row,
                None => div().text_color(palette.muted).child(choice.place()).into_any_element(),
            })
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
                div()
                    .relative()
                    .child(
                        answer_button("start-options", "Don’t ask again ▾", false, !sending, palette)
                            .debug_selector(|| "start-options".into())
                            .map(|button| {
                                if sending {
                                    return button;
                                }
                                button.menu_trigger(
                                    state.options,
                                    cx,
                                    |this| card_state(this).is_some_and(|card| card.options),
                                    |this, _, cx| toggle_menu(this, StartMenu::Options, cx),
                                )
                            }),
                    )
                    .when_some(options_phase, |frame, phase| {
                        let menu = menu_box("start-options-menu", 360., palette)
                            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| close_menus(this, cx)))
                            .children(always_rows)
                            .child(
                                menu_row_marked(
                                    "start-settings",
                                    "Settings".into(),
                                    None,
                                    false,
                                    Some(div().w(px(14.)).into_any_element()),
                                    palette,
                                )
                                .debug_selector(|| "start-settings".into())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    close_menus(this, cx);
                                    this.open_settings(
                                        super::SettingsSection::Page(crate::pages::PageId::Subsessions),
                                        window,
                                        cx,
                                    )
                                })),
                            );
                        frame.child(menu_layer(
                            phase.menu("start-options-menu", 4., menu),
                            Anchor::BottomLeft,
                        ))
                    }),
            )
            // Over the answers, so they stay under the pointer for the second click.
            .when(state.answer.missed(), |element| element.child(missed_line(palette)))
            .child(
                h_flex()
                    .gap(px(8.))
                    .justify_end()
                    .child(answer(
                        answer_button("start-here", "Do it here  Esc", false, !sending, palette),
                        StartAnswer::Here,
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
                        )
                        .debug_selector(|| "start-new".into()),
                        StartAnswer::New,
                    )),
            )
            .when_some(state.problem.clone(), |element, problem| {
                element.child(div().text_color(palette.destructive).child(problem))
            })
            .into_any_element()
    }
}
