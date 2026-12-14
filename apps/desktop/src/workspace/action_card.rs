//! An agent's request to run a Confirm-tier app action (delete a session), as a card over the composer of the
//! session that asked, modelled on the session-start card (`session_start.rs`): Approve runs it, Decline refuses it.
//! Either answer reaches the agent as a message (`nexus_workbench::app_actions::confirm`). The workspace follows the
//! open session's requests and sends the answers (`session_start.rs`, beside the session-start card).
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::app_actions::ActionRequest;
use nexus_workbench::session_choice::{ChoiceKey, Preference, shortcut};

use super::Workspace;
use super::code_dock::{answer_button, card, card_head};
use crate::palette::Palette;

pub(super) use nexus_desktop_code_view::action_card::ActionCard;

/// The card over the composer for `request`, the open session's oldest of `count`.
pub(super) fn render_action_card(
    action: &ActionCard,
    request: &ActionRequest,
    count: usize,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let sending = action.sending;
    card(palette)
        .id("action-request-card")
        .track_focus(&action.focus)
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
            let mods = event.keystroke.modifiers;
            // The session-start card's keys: Esc declines, Ctrl/⌘↵ approves.
            let approve = shortcut(ChoiceKey {
                key: &event.keystroke.key,
                control: mods.control,
                command: mods.platform,
                alt: mods.alt,
                shift: mods.shift,
                ..Default::default()
            })
            .map(|choice| choice == Preference::New);
            if let Some(approve) = approve {
                cx.stop_propagation();
                this.answer_action_request(approve, cx);
            }
        }))
        .child(
            h_flex()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .child(card_head(Lucide::TriangleAlert, request.question.clone(), palette)),
                )
                .when(count > 1, |row| row.child(format!("{count} requests"))),
        )
        .child(div().text_color(palette.muted).child(request.detail.clone()))
        .child(
            div()
                .text_color(palette.muted)
                .child(format!("This session's agent asks to run {}.", request.action)),
        )
        .child(
            h_flex()
                .gap(px(8.))
                .justify_end()
                .child(
                    answer_button("action-decline", "Decline  Esc", false, !sending, palette)
                        .on_click(cx.listener(|this, _, _, cx| this.answer_action_request(false, cx))),
                )
                .child(
                    answer_button(
                        "action-approve",
                        if sending { "Working…" } else { "Approve  Ctrl/⌘↵" },
                        true,
                        !sending,
                        palette,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.answer_action_request(true, cx))),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;
    use std::sync::{Arc, Mutex};

    use gpui_kit::TestAppContext;
    use serde_json::{Value, json};

    use super::*;
    use crate::code::CodeProject;
    use crate::code::cloud_children::tests::session;
    use crate::workspace::View;
    use crate::workspace::code_view::CodeView;
    use crate::workspace::machine_source::MachineSource;

    #[gpui_kit::test]
    fn the_card_follows_the_request_and_its_answers_go_to_the_session_that_asked(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let _agents = crate::code_run::fixture_agents(Vec::new());
        let (gateway, _) = crate::gateway::Gateway::start();
        let (_, events) = futures::channel::mpsc::unbounded();
        let (_, arrivals) = futures::channel::mpsc::unbounded();
        let sent: Arc<Mutex<Vec<(&'static str, Value)>>> = Arc::default();
        let (workspace, cx) = cx.add_window_view(|window, cx| {
            let mut workspace = Workspace::with_machine_source(
                Arc::new(gateway),
                events,
                arrivals,
                false,
                MachineSource::isolated(),
                window,
                cx,
            );
            workspace._code_poll = gpui_kit::Task::ready(());
            let mut lead = session("lead", "project", None);
            lead.action_requests = vec![ActionRequest {
                id: "r_1".into(),
                action: "session.delete".into(),
                question: "Delete “Old work”?".into(),
                detail: "It goes for good.".into(),
            }];
            workspace.projects = vec![CodeProject {
                id: "project".into(),
                name: "project".into(),
                branch: None,
                pinned: false,
                remotes: Vec::new(),
                sessions: vec![lead],
                machine: None,
                added_at: 0,
                empty_workspace: false,
            }];
            let calls = sent.clone();
            let runs = super::super::runs::Runs::deferred(
                "test-machine",
                Arc::new(move |command, args| {
                    calls.lock().unwrap().push((command, args));
                    let (send, receive) = futures::channel::oneshot::channel();
                    let _ = send.send(Ok(json!({"status": "declined"})));
                    receive
                }),
            );
            workspace.code_state.run_fixtures.insert("lead".into(), runs);
            workspace.view = View::Code(CodeView::new("lead".into(), window, cx));
            workspace
        });
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.follow_action_request(window, cx);
            let View::Code(view) = &workspace.view else {
                panic!("a session view")
            };
            assert_eq!(view.action_card.request.as_deref(), Some("r_1"));
            workspace.answer_action_request(false, cx);
            // One answer at a time: a second press waits for the first.
            workspace.answer_action_request(true, cx);
        });
        // The view loads its transcript too; only the answers matter here.
        let answers: Vec<_> = sent
            .lock()
            .unwrap()
            .iter()
            .filter(|(command, _)| *command == "wb_app_action_answer")
            .cloned()
            .collect();
        assert_eq!(
            answers,
            vec![(
                "wb_app_action_answer",
                json!({ "threadId": "lead", "requestId": "r_1", "approve": false })
            )]
        );
    }
}
