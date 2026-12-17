use core::prelude::v1::test;
use std::cell::RefCell;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use gpui_kit::prelude::*;

use super::*;
use crate::workspace::acp_review::Preparation;

actions!(acp_review_test, [WorkspaceEscape]);

struct Fixture {
    workspace_actions: Rc<RefCell<usize>>,
    _intercept: Subscription,
}

impl Render for Fixture {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let actions = self.workspace_actions.clone();
        div()
            .id("acp-review-fixture")
            .size_full()
            .capture_key_down(capture_key)
            .children(dialog(window, cx))
            .on_action(move |_: &WorkspaceEscape, _, _| *actions.borrow_mut() += 1)
    }
}

fn open(cx: &mut App) -> (AnyWindowHandle, Rc<RefCell<usize>>) {
    let actions = Rc::new(RefCell::new(0));
    let (window, _) = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
        let id = window.window_handle().window_id();
        cx.new(|cx| Fixture {
            workspace_actions: actions.clone(),
            _intercept: cx.intercept_keystrokes(move |event, window, cx| {
                if window.window_handle().window_id() == id {
                    intercept(event, window, cx);
                }
            }),
        })
    })
    .unwrap();
    (window, actions)
}

fn details() -> ReviewDetails {
    ReviewDetails {
        name: "Fixture".into(),
        executable: Ok("/example/acp".into()),
        args: (0..120).map(|index| format!("argument {index}")).collect(),
        working_folder: None,
        environment_names: Vec::new(),
        preparation: Preparation::Ready,
        requested_groups: Vec::new(),
        tools_enabled: false,
    }
}

#[gpui_kit::test]
fn mounts_one_window_and_routes_keys_to_review_before_workspace(cx: &mut TestAppContext) {
    let sent = Rc::new(RefCell::new(Vec::new()));
    let (target, background, workspace_actions) = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::ui::palette::Theme(crate::ui::palette::Palette::solid_for(true)));
        cx.bind_keys([KeyBinding::new("escape", WorkspaceEscape, None)]);
        let (target, actions) = open(cx);
        let (background, _) = open(cx);
        let sent = sent.clone();
        let authority = ExecutionAuthority::from_read(Arc::new(AtomicU64::new(1)), 1);
        mount(
            target,
            authority,
            details(),
            move |answer, _, _| {
                sent.borrow_mut().push(answer.decision);
                Task::ready(Ok(()))
            },
            cx,
        );
        (target, background, actions)
    });

    cx.update(|cx| {
        assert!(target.update(cx, |_, window, cx| dialog(window, cx).is_some()).unwrap());
        assert!(
            background
                .update(cx, |_, window, cx| dialog(window, cx).is_none())
                .unwrap()
        );
    });
    cx.simulate_keystrokes(background, "tab tab enter");
    cx.simulate_keystrokes(target, "pagedown end down home pageup tab tab enter");
    assert_eq!(*sent.borrow(), [ReviewDecision::ApproveAndSave]);
    assert_eq!(*workspace_actions.borrow(), 0);

    cx.update(|cx| {
        let sent = sent.clone();
        let authority = ExecutionAuthority::from_read(Arc::new(AtomicU64::new(1)), 1);
        mount(
            target,
            authority,
            details(),
            move |answer, _, _| {
                sent.borrow_mut().push(answer.decision);
                Task::ready(Ok(()))
            },
            cx,
        );
    });
    cx.simulate_keystrokes(target, "escape");
    assert_eq!(*sent.borrow(), [ReviewDecision::ApproveAndSave]);
    assert_eq!(*workspace_actions.borrow(), 0);
}

#[gpui_kit::test]
fn held_tab_and_enter_cannot_advance_or_approve_the_review(cx: &mut TestAppContext) {
    let sent = Rc::new(RefCell::new(Vec::new()));
    let target = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::ui::palette::Theme(crate::ui::palette::Palette::solid_for(true)));
        let (target, _) = open(cx);
        let sent = sent.clone();
        let authority = ExecutionAuthority::from_read(Arc::new(AtomicU64::new(1)), 1);
        mount(
            target,
            authority,
            details(),
            move |answer, _, _| {
                sent.borrow_mut().push(answer.decision);
                Task::ready(Ok(()))
            },
            cx,
        );
        target
    });

    cx.simulate_keystrokes(target, "tab");
    cx.update(|cx| {
        target
            .update(cx, |_, window, cx| {
                for key in ["tab", "enter"] {
                    let result = window.dispatch_event(
                        PlatformInput::KeyDown(KeyDownEvent {
                            keystroke: Keystroke::parse(key).unwrap(),
                            is_held: true,
                            prefer_character_input: false,
                        }),
                        cx,
                    );
                    assert!(result.default_prevented, "capture missed held {key}");
                }
            })
            .unwrap();
    });
    assert!(sent.borrow().is_empty());
    cx.simulate_keystrokes(target, "enter");
    assert_eq!(*sent.borrow(), [ReviewDecision::Decline]);
}

#[gpui_kit::test]
fn revoked_owner_loses_review_before_its_window_redraws(cx: &mut TestAppContext) {
    let epoch = Arc::new(AtomicU64::new(1));
    let target = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::ui::palette::Theme(crate::ui::palette::Palette::solid_for(true)));
        let (target, _) = open(cx);
        let authority = ExecutionAuthority::from_read(epoch.clone(), 1);
        mount(
            target,
            authority,
            details(),
            |_, _, _| panic!("revoked decision reached adapter"),
            cx,
        );
        target
    });
    cx.simulate_keystrokes(target, "tab tab");
    epoch.store(2, Ordering::SeqCst);
    cx.simulate_keystrokes(target, "enter");
    cx.update(|cx| assert!(target.update(cx, |_, window, cx| dialog(window, cx).is_none()).unwrap()));
}

#[gpui_kit::test]
fn a_late_save_cannot_replace_a_review_mounted_in_another_window(cx: &mut TestAppContext) {
    let (saved, answer) = futures::channel::oneshot::channel();
    let answer = RefCell::new(Some(answer));
    let (first, second) = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::ui::palette::Theme(crate::ui::palette::Palette::solid_for(true)));
        let (first, _) = open(cx);
        let (second, _) = open(cx);
        let owner = ExecutionAuthority::from_read(Arc::new(AtomicU64::new(1)), 1);
        mount(
            first,
            owner,
            details(),
            move |_, _, cx| {
                let answer = answer.borrow_mut().take().expect("one approval");
                cx.spawn(async move |_| answer.await.expect("save answers"))
            },
            cx,
        );
        (first, second)
    });
    cx.simulate_keystrokes(first, "tab tab enter");

    let approvals = Rc::new(RefCell::new(Vec::new()));
    cx.update(|cx| {
        let approved = approvals.clone();
        let owner = ExecutionAuthority::from_read(Arc::new(AtomicU64::new(1)), 1);
        mount(
            second,
            owner,
            details(),
            move |answer, _, _| {
                approved.borrow_mut().push(answer.decision);
                Task::ready(Ok(()))
            },
            cx,
        );
    });
    saved.send(Err(ReviewError::SaveFailed)).unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(first, "tab tab enter");
    assert!(approvals.borrow().is_empty());
    cx.simulate_keystrokes(second, "tab tab enter");
    assert_eq!(*approvals.borrow(), [ReviewDecision::ApproveAndSave]);
}

#[test]
fn a_read_from_another_current_sign_in_cannot_bind_the_review_surface() {
    use crate::backend::{AccountCredential, Backend};
    use crate::gateway::Gateway;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let url = "http://127.0.0.1:9";
    let (first, _) = Gateway::for_authenticated_view_test_at(runtime.handle().clone(), url, "fixture-key");
    let (second, _) = Gateway::for_authenticated_view_test_at(runtime.handle().clone(), url, "fixture-key");
    let AccountCredential::SignedIn(first_read) = first.account_credential().unwrap() else {
        panic!("fixture sign-in");
    };
    let AccountCredential::SignedIn(second_read) = second.account_credential().unwrap() else {
        panic!("fixture sign-in");
    };
    assert!(first_read.current() && second_read.current());
    let backend: Arc<dyn Backend> = Arc::new(first);
    assert!(account_for_read(&backend, &first_read).is_some());
    assert!(account_for_read(&backend, &second_read).is_none());
}

#[gpui_kit::test]
fn hidden_save_failure_cannot_reopen_after_account_revocation(cx: &mut TestAppContext) {
    let epoch = Arc::new(AtomicU64::new(1));
    let (saved, reply) = futures::channel::oneshot::channel();
    let reply = RefCell::new(Some(reply));
    let (target, review) = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::ui::palette::Theme(crate::ui::palette::Palette::solid_for(true)));
        let (target, _) = open(cx);
        let owner = ExecutionAuthority::from_read(epoch.clone(), 1);
        mount(
            target,
            owner,
            details(),
            move |answer, _, cx| {
                assert_eq!(answer.decision, ReviewDecision::ApproveAndSave);
                let reply = reply.borrow_mut().take().unwrap();
                cx.spawn(async move |_| reply.await.unwrap())
            },
            cx,
        );
        (target, cx.global::<Presentation>().dialog.clone())
    });
    cx.simulate_keystrokes(target, "tab tab enter escape");
    cx.update(|cx| assert!(!review.read(cx).is_open()));
    epoch.store(2, Ordering::SeqCst);
    saved.send(Err(ReviewError::SaveFailed)).unwrap();
    cx.run_until_parked();
    cx.update(|cx| assert!(!review.read(cx).is_open()));
}

struct Target(AnyWindowHandle);
impl Global for Target {}

#[gpui_kit::test]
fn notifications_reopen_fresh_reviews_and_wait_for_the_only_save(cx: &mut TestAppContext) {
    use std::cell::Cell;
    let data = tempfile::tempdir().unwrap();
    let (runner, _events) = crate::code_run::test_runner(data.path().into(), "http://127.0.0.1:9|a");
    let runner = Rc::new(runner);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let url = "http://127.0.0.1:9";
    let gateway = AccountGateway::fixture(Arc::new(crate::gateway::Gateway::for_view_test_at(
        runtime.handle().clone(),
        url,
    )));
    let bind = |org: &str, cx: &mut App| {
        let account_data = Account::from_json(&serde_json::json!({
            "tenant":{"id":org,"slug":org,"name":"Example","kind":"organization"},
            "user":{"id":"user","email":"person@example.test"}
        }))
        .unwrap();
        let identity = Identity::at(url, "fixture".into(), &account_data).unwrap();
        account(
            &runner,
            &account_data,
            gateway.clone(),
            identity,
            ExecutionAuthority::from_read(Arc::new(AtomicU64::new(1)), 1),
            cx,
        );
    };
    let (mut notify, changes) = mpsc::channel(0);
    let loads = Rc::new(Cell::new(0));
    let (finish, reply) = futures::channel::oneshot::channel();
    let reply = Rc::new(RefCell::new(Some(reply)));
    let target = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::ui::palette::Theme(crate::ui::palette::Palette::solid_for(true)));
        let (target, _) = open(cx);
        cx.set_global(Target(target));
        let loads = loads.clone();
        install(
            runner.clone(),
            changes,
            move || {
                let n = loads.get() + 1;
                loads.set(n);
                let reply = reply.clone();
                std::future::ready(match n {
                    1 => Some(Err(())),
                    2..=5 => Some(Ok(PendingReview {
                        details: ReviewDetails {
                            preparation: if n == 4 {
                                Preparation::Failed
                            } else {
                                Preparation::Ready
                            },
                            ..details()
                        },
                        submit: Box::new(move |answer, _, cx| {
                            assert_eq!(n, 5);
                            assert_eq!(answer.decision, ReviewDecision::ApproveAndSave);
                            let reply = reply.borrow_mut().take().expect("only one save");
                            cx.spawn(async move |_| reply.await.unwrap())
                        }),
                    })),
                    _ => None,
                })
            },
            |_, cx| Some(cx.global::<Target>().0),
            || {},
            cx,
        );
        bind("a", cx);
        target
    });
    notify.try_send(()).unwrap();
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(target, cx);
    let reopen_button = |visual: &mut VisualTestContext| {
        // Release builds omit debug selectors. Click inside the top-right review button.
        let row = px(crate::ui::tokens::ROW_HEIGHT);
        let position = visual.update(|window, _| point(window.viewport_size().width - row * 2., row * 2.5));
        visual.simulate_click(position, Modifiers::none());
        visual.run_until_parked();
    };
    reopen_button(&mut visual);
    assert_eq!(loads.get(), 2);
    cx.simulate_keystrokes(target, "space enter");
    cx.update(|cx| assert!(cx.global::<Presentation>().dialog.read(cx).is_open()));
    cx.simulate_keystrokes(target, "escape");
    let old = cx.update(|cx| cx.global::<Presentation>().id);
    reopen_button(&mut visual);
    cx.update(|cx| {
        assert_ne!(cx.global::<Presentation>().id, old);
        target.update(cx, |_, window, cx| reopen(old, window, cx)).unwrap();
        bind("a", cx);
    });
    cx.run_until_parked();
    assert_eq!(loads.get(), 3);
    visual.simulate_click(point(px(1.), px(1.)), Modifiers::none());
    cx.run_until_parked();
    reopen_button(&mut visual);
    assert_eq!(loads.get(), 4);
    cx.simulate_keystrokes(target, "tab tab enter");
    cx.run_until_parked();
    assert_eq!(loads.get(), 5);
    cx.simulate_keystrokes(target, "enter");
    cx.update(|cx| assert!(cx.global::<Presentation>().dialog.read(cx).is_open()));
    cx.simulate_keystrokes(target, "tab tab enter escape");
    notify.try_send(()).unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(target, "tab tab enter");
    assert_eq!(loads.get(), 5);
    cx.update(|cx| {
        bind("b", cx);
        assert!(!cx.has_global::<Presentation>());
        target.update(cx, |_, window, cx| reopen(old, window, cx)).unwrap();
    });
    finish.send(Err(ReviewError::SaveFailed)).unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(!cx.has_global::<Presentation>());
        withdraw(cx);
    });
}
