use core::prelude::v1::test;
use std::cell::RefCell;
use std::rc::Rc;

use futures::channel::oneshot;

use super::*;

struct Frame(Entity<AcpReviewDialog>, FocusHandle);

impl Render for Frame {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.1)
            .size_full()
            .bg(crate::pages::palette(cx).background)
            .child(self.0.clone())
    }
}

fn details() -> ReviewDetails {
    ReviewDetails {
        name: "Example ACP".into(),
        executable: Ok("/opt/example/bin/example-acp".into()),
        args: vec!["--transport".into(), "stdio".into(), "two words".into(), String::new()],
        working_folder: Some("/tmp/example-project".into()),
        environment_names: vec!["EXAMPLE_TOKEN".into()],
        preparation: Preparation::Ready,
        requested_groups: vec![ToolGroup::Memory, ToolGroup::Terminal],
        tools_enabled: true,
    }
}

fn init(cx: &mut App) {
    gpui_kit::init(cx);
    cx.set_global(crate::ui::palette::Theme(Palette::solid_for(true)));
}

fn fixture(cx: &mut TestAppContext) -> (Entity<AcpReviewDialog>, &mut VisualTestContext) {
    cx.update(init);
    let (frame, cx) = cx.add_window_view(|window, cx| {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Frame(cx.new(|cx| AcpReviewDialog::new(|_, _| true, cx)), focus)
    });
    (frame.read_with(cx, |frame, _| frame.0.clone()), cx)
}

fn record(
    sent: &Rc<RefCell<Vec<ReviewSubmission>>>,
) -> impl Fn(ReviewSubmission, &mut Window, &mut App) -> Task<Result<(), ReviewError>> + 'static {
    let sent = sent.clone();
    move |answer, _, _| {
        sent.borrow_mut().push(answer);
        Task::ready(Ok(()))
    }
}

#[gpui_kit::test]
fn explicit_keyboard_approval_is_sent_once_while_the_save_is_pending(cx: &mut TestAppContext) {
    let (dialog, cx) = fixture(cx);
    let proposal_id = Uuid::new_v4();
    let sent = Rc::new(RefCell::new(Vec::new()));
    let (saved, reply) = oneshot::channel();
    let reply = RefCell::new(Some(reply));
    let previous_focus = cx.update(|window, cx| window.focused(cx).unwrap());
    cx.update(|window, cx| {
        dialog.update(cx, |dialog, cx| {
            let sent = sent.clone();
            dialog.present(
                proposal_id,
                details(),
                move |answer, _, cx| {
                    sent.borrow_mut().push(answer);
                    {
                        let reply = reply.borrow_mut().take().expect("one save attempt");
                        cx.spawn(async move |_| reply.await.expect("save replies"))
                    }
                },
                window,
                cx,
            );
        });
    });
    cx.simulate_keystrokes("tab tab enter enter escape");
    assert_eq!(
        sent.borrow().as_slice(),
        [ReviewSubmission {
            proposal_id,
            decision: ReviewDecision::ApproveAndSave
        }]
    );
    dialog.read_with(cx, |dialog, _| {
        assert!(matches!(
            dialog.open.as_ref().unwrap().stage,
            Stage::Submitting(ReviewDecision::ApproveAndSave)
        ));
    });

    assert!(!dialog.read_with(cx, |dialog, _| dialog.is_open()));
    cx.update(|window, _| assert!(previous_focus.is_focused(window)));
    saved.send(Ok(())).unwrap();
    cx.run_until_parked();
    assert!(dialog.read_with(cx, |dialog, _| dialog.open.is_none()));
}

#[gpui_kit::test]
fn typing_keeps_the_card_open_and_escape_dismisses_without_deciding(cx: &mut TestAppContext) {
    let (dialog, cx) = fixture(cx);
    let proposal_id = Uuid::new_v4();
    let sent = Rc::new(RefCell::new(Vec::new()));
    cx.update(|window, cx| {
        dialog.update(cx, |dialog, cx| {
            dialog.present(proposal_id, details(), record(&sent), window, cx)
        });
    });
    let presentation = dialog.read_with(cx, |dialog, _| dialog.presentation);
    cx.simulate_keystrokes("space enter");
    assert!(dialog.read_with(cx, |dialog, _| dialog.is_open()));
    cx.simulate_keystrokes("escape");
    cx.update(|window, cx| {
        dialog.update(cx, |dialog, cx| {
            dialog.submit(presentation, ReviewDecision::ApproveAndSave, window, cx)
        });
    });
    assert!(sent.borrow().is_empty());
    assert!(dialog.read_with(cx, |dialog, _| dialog.open.is_none()));
}

#[gpui_kit::test]
fn stale_actions_cannot_decide_a_replaced_or_withdrawn_request(cx: &mut TestAppContext) {
    let (dialog, cx) = fixture(cx);
    let old_id = Uuid::new_v4();
    let new_id = Uuid::new_v4();
    let sent = Rc::new(RefCell::new(Vec::new()));
    cx.update(|window, cx| {
        dialog.update(cx, |dialog, cx| {
            dialog.present(old_id, details(), record(&sent), window, cx);
            let old_presentation = dialog.presentation;
            dialog.present(new_id, details(), record(&sent), window, cx);
            dialog.submit(old_presentation, ReviewDecision::ApproveAndSave, window, cx);
            dialog.invalidate(old_id, window, cx);
            assert_eq!(dialog.open.as_ref().unwrap().id, new_id);
            let new_presentation = dialog.presentation;
            dialog.invalidate(new_id, window, cx);
            dialog.submit(new_presentation, ReviewDecision::ApproveAndSave, window, cx);
        });
    });
    assert!(sent.borrow().is_empty());
}

#[gpui_kit::test]
fn late_save_failure_cannot_update_the_replacement(cx: &mut TestAppContext) {
    let (dialog, cx) = fixture(cx);
    let old_id = Uuid::new_v4();
    let new_id = Uuid::new_v4();
    let sent = Rc::new(RefCell::new(Vec::new()));
    let (saved, reply) = oneshot::channel();
    let reply = RefCell::new(Some(reply));
    cx.update(|window, cx| {
        dialog.update(cx, |dialog, cx| {
            dialog.present(
                old_id,
                details(),
                move |_, _, cx| {
                    let reply = reply.borrow_mut().take().expect("one save attempt");
                    cx.spawn(async move |_| reply.await.expect("save replies"))
                },
                window,
                cx,
            );
            dialog.submit(dialog.presentation, ReviewDecision::ApproveAndSave, window, cx);
            dialog.present(new_id, details(), record(&sent), window, cx);
        });
    });
    saved.send(Err(ReviewError::SaveFailed)).unwrap();
    cx.run_until_parked();
    assert!(dialog.read_with(cx, |dialog, _| matches!(
        dialog.open.as_ref().unwrap().stage,
        Stage::Pending
    )));
    cx.simulate_keystrokes("tab enter");
    assert_eq!(
        sent.borrow().as_slice(),
        [ReviewSubmission {
            proposal_id: new_id,
            decision: ReviewDecision::Decline
        }]
    );
}

#[gpui_kit::test]
fn unresolved_executable_or_missing_local_values_block_approval(cx: &mut TestAppContext) {
    let (dialog, cx) = fixture(cx);
    let sent = Rc::new(RefCell::new(Vec::new()));
    for mut details in [
        ReviewDetails {
            executable: Err("Executable was not found."),
            ..details()
        },
        ReviewDetails {
            preparation: Preparation::Blocked,
            ..details()
        },
    ] {
        let proposal_id = Uuid::new_v4();
        details.tools_enabled = false;
        cx.update(|window, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.present(proposal_id, details, record(&sent), window, cx);
                dialog.submit(dialog.presentation, ReviewDecision::ApproveAndSave, window, cx);
            });
        });
        cx.simulate_keystrokes("tab tab enter");
        assert_eq!(
            sent.borrow_mut().pop(),
            Some(ReviewSubmission {
                proposal_id,
                decision: ReviewDecision::Decline
            })
        );
    }
}

#[gpui_kit::test]
fn save_error_stays_visible_until_dismissed_without_retry(cx: &mut TestAppContext) {
    let (dialog, cx) = fixture(cx);
    let sent = Rc::new(RefCell::new(Vec::new()));
    let proposal_id = Uuid::new_v4();
    cx.update(|window, cx| {
        dialog.update(cx, |dialog, cx| {
            let sent = sent.clone();
            dialog.present(
                proposal_id,
                details(),
                move |answer, _, _| {
                    sent.borrow_mut().push(answer);
                    Task::ready(Err(ReviewError::Stale))
                },
                window,
                cx,
            );
        });
    });
    cx.simulate_keystrokes("tab tab enter");
    dialog.read_with(cx, |dialog, _| {
        assert!(matches!(
            dialog.open.as_ref().unwrap().stage,
            Stage::Failed(ReviewError::Stale)
        ));
    });
    cx.simulate_keystrokes("tab enter");
    assert_eq!(
        sent.borrow().as_slice(),
        [ReviewSubmission {
            proposal_id,
            decision: ReviewDecision::ApproveAndSave
        }]
    );
    assert!(dialog.read_with(cx, |dialog, _| dialog.open.is_none()));
}

#[gpui_kit::test]
fn escape_hides_a_save_and_retry_requires_fresh_approval(cx: &mut TestAppContext) {
    let (dialog, cx) = fixture(cx);
    let sent = Rc::new(RefCell::new(Vec::new()));
    let (failed, reply) = oneshot::channel();
    let reply = RefCell::new(Some(reply));
    let proposal_id = Uuid::new_v4();
    cx.update(|window, cx| {
        dialog.update(cx, |dialog, cx| {
            let sent = sent.clone();
            dialog.present(
                proposal_id,
                details(),
                move |answer, _, cx| {
                    sent.borrow_mut().push(answer);
                    match reply.borrow_mut().take() {
                        Some(reply) => cx.spawn(async move |_| reply.await.expect("save replies")),
                        None => Task::ready(Ok(())),
                    }
                },
                window,
                cx,
            );
        });
    });
    cx.simulate_keystrokes("tab tab enter escape enter");
    assert!(dialog.read_with(cx, |dialog, _| dialog.has_review() && !dialog.is_open()));
    assert_eq!(sent.borrow().len(), 1);

    failed.send(Err(ReviewError::SaveFailed)).unwrap();
    cx.run_until_parked();
    dialog.read_with(cx, |dialog, _| {
        assert!(dialog.is_open());
        assert!(matches!(
            dialog.open.as_ref().unwrap().stage,
            Stage::Failed(ReviewError::SaveFailed)
        ));
    });
    assert_eq!(sent.borrow().len(), 1);
    cx.simulate_keystrokes("tab tab enter");

    let approval = ReviewSubmission {
        proposal_id,
        decision: ReviewDecision::ApproveAndSave,
    };
    assert_eq!(*sent.borrow(), [approval, approval]);
    assert!(!dialog.read_with(cx, |dialog, _| dialog.has_review()));
}

#[gpui_kit::test]
fn a_new_preview_of_the_same_proposal_requires_its_own_decision(cx: &mut TestAppContext) {
    let (dialog, cx) = fixture(cx);
    let id = Uuid::new_v4();
    let sent = Rc::new(RefCell::new(Vec::new()));
    cx.update(|window, cx| {
        dialog.update(cx, |dialog, cx| {
            dialog.present(
                id,
                details(),
                |_, _, _| Task::ready(Err(ReviewError::SaveFailed)),
                window,
                cx,
            );
            dialog.submit(dialog.presentation, ReviewDecision::ApproveAndSave, window, cx);
        });
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        dialog.update(cx, |dialog, cx| {
            let stale = dialog.presentation;
            let changed = ReviewDetails {
                executable: Ok("/different/example-acp".into()),
                ..details()
            };
            dialog.present(id, changed, record(&sent), window, cx);
            dialog.submit(stale, ReviewDecision::ApproveAndSave, window, cx);
        });
    });
    assert!(sent.borrow().is_empty());
    cx.simulate_keystrokes("tab tab enter");
    assert_eq!(
        sent.borrow().as_slice(),
        [ReviewSubmission {
            proposal_id: id,
            decision: ReviewDecision::ApproveAndSave
        }]
    );
}

#[test]
fn literal_arguments_keep_empty_slots_and_whitespace_visible() {
    let args = ["", "two words", " padded ", "a\\b", "a\"b"];
    let rendered = args.iter().map(literal).collect::<Vec<_>>();
    assert_eq!(
        rendered,
        [r#""""#, r#""two words""#, r#"" padded ""#, r#""a\\b""#, r#""a\"b""#]
    );
}

#[test]
fn environment_names_distinguish_literal_none_from_an_empty_list() {
    let named = DisplayDetails::new(ReviewDetails {
        environment_names: vec!["None".into(), "first\nsecond".into()],
        ..details()
    });
    let empty = DisplayDetails::new(ReviewDetails {
        environment_names: vec![],
        ..details()
    });

    assert_eq!(named.environment_names.as_ref(), "\"None\"\n\"first\\nsecond\"");
    assert_eq!(empty.environment_names.as_ref(), "None");
}

actions!(acp_review_fixture, [Close, Quit, WorkspaceShortcut]);

#[gpui_kit::test]
fn navigation_scrolls_rendered_details_without_deciding_or_leaking_keys(cx: &mut TestAppContext) {
    let (dialog, cx) = fixture(cx);
    let received = Rc::new(RefCell::new(Vec::new()));
    let sent = Rc::new(RefCell::new(Vec::new()));
    let proposal_id = Uuid::new_v4();
    let (close_key, quit_key, _interceptor) = cx.update(|_, cx| {
        let (close_key, quit_key) = if cx.platform_info().is_mac() {
            ("cmd-w", "cmd-q")
        } else {
            ("ctrl-w", "ctrl-q")
        };
        cx.bind_keys([
            KeyBinding::new(close_key, Close, None),
            KeyBinding::new(quit_key, Quit, None),
            KeyBinding::new("down", WorkspaceShortcut, None),
            KeyBinding::new("pagedown", WorkspaceShortcut, None),
            KeyBinding::new("end", WorkspaceShortcut, None),
            KeyBinding::new("shift-down", WorkspaceShortcut, None),
        ]);
        let observed = received.clone();
        cx.on_action(move |_: &Close, _| observed.borrow_mut().push("close"));
        let observed = received.clone();
        cx.on_action(move |_: &Quit, _| observed.borrow_mut().push("quit"));
        let observed = received.clone();
        cx.on_action(move |_: &WorkspaceShortcut, _| observed.borrow_mut().push("workspace"));
        let dialog = dialog.clone();
        let interceptor = cx.intercept_keystrokes(move |event, window, cx| {
            dialog.update(cx, |dialog, cx| dialog.key(&event.keystroke, window, cx));
        });
        (close_key, quit_key, interceptor)
    });

    let overflow = || ReviewDetails {
        args: (0..100).map(|i| format!("argument-{i}")).collect(),
        ..details()
    };
    cx.update(|window, cx| {
        dialog.update(cx, |dialog, cx| {
            dialog.present(proposal_id, overflow(), record(&sent), window, cx);
        });
    });
    cx.simulate_keystrokes("tab tab");
    let scroll = dialog.read_with(cx, |dialog, _| dialog.scroll.clone());
    let page = scroll.bounds().size.height;
    let row = px(tokens::ROW_HEIGHT);
    let bottom = -scroll.max_offset().y;
    assert!(page > row);
    assert!(bottom < -page - row);
    assert_eq!(scroll.offset().y, px(0.));

    for (key, offset) in [
        ("down", -row),
        ("shift-down", -row),
        ("pagedown", -row - page),
        ("up", -page),
        ("pageup", px(0.)),
        ("end", bottom),
        ("down", bottom),
        ("home", px(0.)),
        ("up", px(0.)),
        ("end", bottom),
    ] {
        cx.simulate_keystrokes(key);
        assert_eq!(scroll.offset().y, offset, "{key}");
    }
    assert!(sent.borrow().is_empty());
    assert!(received.borrow().is_empty());
    cx.update(|window, cx| {
        assert!(dialog.read(cx).primary.is_focused(window));
    });

    cx.simulate_keystrokes(&format!("{close_key} {quit_key}"));
    assert_eq!(*received.borrow(), ["close", "quit"]);
    assert!(sent.borrow().is_empty());

    cx.update(|window, cx| {
        dialog.update(cx, |dialog, cx| {
            dialog.present(proposal_id, overflow(), record(&sent), window, cx);
        });
    });
    cx.simulate_keystrokes("up");
    dialog.read_with(cx, |dialog, _| {
        assert!(dialog.scroll.max_offset().y > px(0.));
        assert_eq!(dialog.scroll.offset().y, px(0.));
    });
    cx.simulate_keystrokes("escape");
    assert!(sent.borrow().is_empty());
    assert!(!dialog.read_with(cx, |dialog, _| dialog.is_open()));
}

#[gpui_kit::test]
fn failed_preparation_blocks_save_but_retains_decline(cx: &mut TestAppContext) {
    let (dialog, cx) = fixture(cx);
    let sent = Rc::new(RefCell::new(Vec::new()));
    let proposal_id = Uuid::new_v4();
    cx.update(|window, cx| {
        dialog.update(cx, |dialog, cx| {
            let details = ReviewDetails {
                preparation: Preparation::Failed,
                environment_names: Vec::new(),
                ..details()
            };
            dialog.present(proposal_id, details, record(&sent), window, cx);
            dialog.submit(dialog.presentation, ReviewDecision::ApproveAndSave, window, cx);
        })
    });
    cx.simulate_keystrokes("tab enter");
    assert_eq!(
        *sent.borrow(),
        [ReviewSubmission {
            proposal_id,
            decision: ReviewDecision::Decline
        }]
    );
}
