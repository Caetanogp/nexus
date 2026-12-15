//! A side chat with the window that shows it: creation, rebinding, its file chips and dictation. Its own lifecycle
//! tests are in `crates/nexus-desktop-side-chat/src/lifecycle_tests.rs`.
use super::{SideChat, Workspace};
use crate::workspace::View;
use gpui_kit::{AppContext, Context, Task, TestAppContext, Window};
use nexus_desktop_side_chat::fakes::{Rpc, attachment, summary};
use serde_json::json;
use std::{cell::Cell, rc::Rc, sync::Arc};

fn workspace(
    window: &mut Window,
    cx: &mut Context<Workspace>,
    rpc: &Rpc,
    source: &str,
    valid: Rc<Cell<bool>>,
) -> Workspace {
    let gateway = crate::gateway::Gateway::for_view_test(crate::code_run::runtime());
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let mut workspace = Workspace::with_machine_source(
        Arc::new(gateway),
        events,
        arrivals,
        false,
        nexus_desktop_sessions::machine_source::MachineSource::isolated(),
        window,
        cx,
    );
    workspace._code_poll = Task::ready(());
    workspace.auth = crate::workspace::Auth::SignedIn;
    workspace.side.side_chat_fixture_runs = Some(rpc.runs(source));
    workspace.side.side_chat_fixture_guard = Some(Rc::new(move || valid.get()));
    workspace.view = View::Code(crate::workspace::code_view::new_code_view("parent".into(), window, cx));
    workspace
}

#[gpui_kit::test]
fn side_chat_create_and_first_send_finish_while_parked_and_bind_fresh_runs(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    cx.update(gpui_kit::init);
    let old = Rpc::default();
    let fresh = Rpc::default();
    let valid = Rc::new(Cell::new(true));
    let saved = {
        let (workspace, cx) = cx.add_window_view(|window, cx| workspace(window, cx, &old, "machine", valid.clone()));
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.create_side_chat(Some("original question".into()), window, cx)
        });
        cx.run_until_parked();
        let create = old.take("wb_side_chat");
        assert_eq!(create.args["threadId"], "parent");
        let saved = workspace.update_in(cx, |workspace, window, cx| {
            let saved = workspace.retain_private_terminals(cx);
            window.remove_window();
            saved
        });
        create
            .answer
            .send(Ok(serde_json::to_value(summary("created", "parent")).unwrap()))
            .unwrap();
        cx.run_until_parked();
        let send = old.take("wb_send_files");
        assert_eq!(send.args["threadId"], "created");
        assert_eq!(send.args["text"], "original question");
        send.answer.send(Ok(json!(true))).unwrap();
        cx.run_until_parked();
        saved
    };
    let (workspace, cx) = cx.add_window_view(|window, cx| workspace(window, cx, &fresh, "machine", valid.clone()));
    workspace.update_in(cx, |workspace, window, cx| {
        {
            workspace.restore_private_terminals(saved, window, cx);
            // Completed parked receipt has not been consumed by the new UI watcher yet.
            workspace.create_side_chat(Some("must not start twice".into()), window, cx);
        }
    });
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(
            workspace.side.side_chat_for.get("parent").map(String::as_str),
            Some("created")
        );
        assert!(!workspace.side.side_chat_busy);
        assert!(workspace.side.side_chats.contains_key("created"));
    });
    assert_eq!(old.count("wb_side_chat"), 1);
    assert_eq!(old.count("wb_send_files"), 1);
    assert_eq!(fresh.count("wb_side_chat"), 0);
    assert_eq!(fresh.count("wb_send_files"), 0);
    fresh.poll("created", "parent");
    cx.run_until_parked();
    let chat = workspace.read_with(cx, |workspace, _| workspace.open_side_chat().unwrap());
    chat.read_with(cx, |chat, cx| {
        assert!(chat.test_ready().0);
        assert!(!chat.test_ready().1);
        assert_eq!(chat.input().read(cx).value().as_ref(), "");
    });
}

#[gpui_kit::test]
fn side_chat_original_source_waits_then_reattaches_and_identity_revoke_is_eager(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    cx.update(gpui_kit::init);
    let rpc = Rpc::default();
    let valid = Rc::new(Cell::new(true));
    let (saved, old_id) = {
        let (workspace, cx) = cx.add_window_view(|window, cx| workspace(window, cx, &rpc, "machine", valid.clone()));
        workspace.update_in(cx, |workspace, window, cx| {
            let chat = cx.new(|cx| {
                SideChat::new(
                    summary("side", "parent"),
                    "Parent".into(),
                    rpc.runs("machine"),
                    window,
                    cx,
                )
            });
            chat.update(cx, |chat, cx| {
                chat.input()
                    .update(cx, |input, cx| input.set_value("kept draft", window, cx));
                chat.test_open_rows_mut().insert("fold".into());
                chat.test_draft_mut().files.push(crate::attachments::Attachment {
                    artifact: None,
                    id: 9,
                    name: "notes.txt".into(),
                    bytes: Arc::new(b"kept bytes".to_vec()),
                    media_type: None,
                    thumbnail: None,
                });
            });
            let id = chat.entity_id();
            workspace.bind_side_chat("parent".into(), "side".into(), chat, window, cx);
            workspace.side.side_chat_visible = true;
            let saved = workspace.retain_private_terminals(cx);
            window.remove_window();
            (saved, id)
        })
    };
    let (workspace, cx) =
        cx.add_window_view(|window, cx| workspace(window, cx, &rpc, "different-machine", valid.clone()));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.restore_private_terminals(saved, window, cx);
        assert!(workspace.open_side_chat().is_none());
        assert!(workspace.waiting_side_chat().is_some());
        assert_eq!(workspace.waiting_side_chat().unwrap().preview().1, "kept draft");
        workspace.side.side_chat_fixture_runs = Some(rpc.runs("machine"));
        workspace.adopt_side_chats(window, cx);
        let chat = workspace.open_side_chat().unwrap();
        assert_ne!(chat.entity_id(), old_id);
        chat.read_with(cx, |chat, cx| {
            assert_eq!(chat.input().read(cx).value().as_ref(), "kept draft");
            assert_eq!(chat.test_draft().files[0].bytes.as_slice(), b"kept bytes");
            assert!(chat.test_open_rows().contains("fold"));
        });
        valid.set(false);
        workspace.handle(
            crate::gateway::Event::SignInFailed("fixture revoked".into()),
            window,
            cx,
        );
        assert!(workspace.side.side_chats.is_empty() && workspace.side.side_chat_waiting.is_empty());
        chat.update(cx, |chat, cx| {
            chat.command("wb_send_back", json!({"threadId":"side"}), false, None, window, cx)
        });
        let saved = workspace.retain_private_terminals(cx);
        drop(saved);
        assert!(workspace.side.side_chat_for.is_empty());
    });
    assert_eq!(rpc.count("wb_send_back"), 0);
    assert_eq!(rpc.count("wb_send_files"), 0);
}

#[gpui_kit::test]
fn side_chat_revocation_cancels_a_parked_creation_before_first_send(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    cx.update(gpui_kit::init);
    let rpc = Rpc::default();
    let valid = Rc::new(Cell::new(true));
    let (saved, create) = {
        let (workspace, cx) = cx.add_window_view(|window, cx| workspace(window, cx, &rpc, "machine", valid.clone()));
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.create_side_chat(Some("question".into()), window, cx)
        });
        cx.run_until_parked();
        let create = rpc.take("wb_side_chat");
        let saved = workspace.update_in(cx, |workspace, window, cx| {
            let saved = workspace.retain_private_terminals(cx);
            window.remove_window();
            saved
        });
        (saved, create)
    };
    valid.set(false);
    create
        .answer
        .send(Ok(serde_json::to_value(summary("side", "parent")).unwrap()))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(rpc.count("wb_send_files"), 0);
    drop(saved);
}

#[gpui_kit::test]
fn side_chat_close_receipt_reaches_the_replacement_workspace_subscription(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    cx.update(gpui_kit::init);
    let rpc = Rpc::default();
    let valid = Rc::new(Cell::new(true));
    let (saved, reply) = {
        let (workspace, cx) = cx.add_window_view(|window, cx| workspace(window, cx, &rpc, "machine", valid.clone()));
        let chat = workspace.update_in(cx, |workspace, window, cx| {
            let chat = cx.new(|cx| {
                SideChat::new(
                    summary("side", "parent"),
                    "Parent".into(),
                    rpc.runs("machine"),
                    window,
                    cx,
                )
            });
            workspace.bind_side_chat("parent".into(), "side".into(), chat.clone(), window, cx);
            chat.update(cx, |chat, cx| chat.close(window, cx));
            chat
        });
        cx.run_until_parked();
        let reply = rpc.take("wb_side_chat_close");
        let saved = workspace.update_in(cx, |workspace, window, cx| {
            let saved = workspace.retain_private_terminals(cx);
            window.remove_window();
            saved
        });
        drop(chat);
        (saved, reply)
    };
    reply.answer.send(Ok(json!(true))).unwrap();
    cx.run_until_parked();
    let (workspace, cx) = cx.add_window_view(|window, cx| workspace(window, cx, &rpc, "machine", valid.clone()));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.view = View::Code(crate::workspace::code_view::new_code_view(
            "other-parent".into(),
            window,
            cx,
        ));
        workspace.restore_private_terminals(saved, window, cx);
    });
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.side.side_chat_for.is_empty());
        assert!(workspace.side.side_chats.is_empty());
    });
    assert_eq!(rpc.count("wb_side_chat_close"), 1);
}

#[gpui_kit::test]
fn side_chat_unavailable_source_preview_projects_confirmed_send_without_resending(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    cx.update(gpui_kit::init);
    let rpc = Rpc::default();
    let valid = Rc::new(Cell::new(true));
    let (saved, write) = {
        let (workspace, cx) = cx.add_window_view(|window, cx| workspace(window, cx, &rpc, "machine", valid.clone()));
        workspace.update_in(cx, |workspace, window, cx| {
            let chat = cx.new(|cx| {
                SideChat::new(
                    summary("side", "parent"),
                    "Parent".into(),
                    rpc.runs("machine"),
                    window,
                    cx,
                )
            });
            workspace.bind_side_chat("parent".into(), "side".into(), chat.clone(), window, cx);
            workspace.side.side_chat_visible = true;
            chat.update(cx, |chat, cx| {
                chat.input()
                    .update(cx, |input, cx| input.set_value("known submitted A", window, cx));
                chat.test_draft_mut().files.push(attachment(7, 5));
                chat.send(false, window, cx);
            });
        });
        cx.run_until_parked();
        let write = rpc.take("wb_send_files");
        let saved = workspace.update_in(cx, |workspace, window, cx| {
            let saved = workspace.retain_private_terminals(cx);
            window.remove_window();
            saved
        });
        (saved, write)
    };
    write.answer.send(Ok(json!(true))).unwrap();
    cx.run_until_parked();
    let (workspace, cx) =
        cx.add_window_view(|window, cx| workspace(window, cx, &rpc, "unavailable-source", valid.clone()));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.restore_private_terminals(saved, window, cx);
        let (_, text, files) = workspace.waiting_side_chat().unwrap().preview();
        assert!(text.is_empty() && files.is_empty());
        workspace.side.side_chat_fixture_runs = Some(rpc.runs("machine"));
        workspace.adopt_side_chats(window, cx);
        let chat = workspace.open_side_chat().unwrap();
        chat.read_with(cx, |chat, cx| {
            assert_eq!(chat.input().read(cx).value().as_ref(), "");
            assert!(chat.test_draft().is_empty());
        });
    });
    assert_eq!(rpc.count("wb_send_files"), 1);
}

#[gpui_kit::test]
fn side_chat_local_store_locator_requires_matching_data_path_and_scope(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    cx.update(gpui_kit::init);
    let rpc = Rpc::default();
    let valid = Rc::new(Cell::new(true));
    let source = |data: &str, scope: &str| nexus_desktop_sessions::runs::Source::Local {
        data: data.into(),
        scope: scope.into(),
    };
    let original = source("/fixture/store-a", "gateway|org");
    let (saved, old_id) = {
        let (view, cx) = cx.add_window_view(|window, cx| workspace(window, cx, &rpc, "unused", valid.clone()));
        view.update_in(cx, |workspace, window, cx| {
            workspace.side.side_chat_fixture_runs = Some(rpc.runs_at(original.clone()));
            let chat = cx.new(|cx| {
                SideChat::new(
                    summary("local-side", "parent"),
                    "Parent".into(),
                    rpc.runs_at(original.clone()),
                    window,
                    cx,
                )
            });
            let old_id = chat.entity_id();
            chat.update(cx, |chat, cx| {
                chat.input()
                    .update(cx, |input, cx| input.set_value("local draft", window, cx))
            });
            workspace.bind_side_chat("parent".into(), "local-side".into(), chat, window, cx);
            workspace.side.side_chat_visible = true;
            let saved = workspace.retain_private_terminals(cx);
            window.remove_window();
            (saved, old_id)
        })
    };
    let (view, cx) = cx.add_window_view(|window, cx| workspace(window, cx, &rpc, "unused", valid.clone()));
    view.update_in(cx, |workspace, window, cx| {
        workspace.side.side_chat_fixture_runs = Some(rpc.runs_at(source("/fixture/store-b", "gateway|org")));
        workspace.restore_private_terminals(saved, window, cx);
        assert!(workspace.open_side_chat().is_none());
        assert_eq!(workspace.waiting_side_chat().unwrap().preview().1, "local draft");
        workspace.side.side_chat_fixture_runs = Some(rpc.runs_at(source("/fixture/store-a", "gateway|another-org")));
        workspace.adopt_side_chats(window, cx);
        assert!(workspace.open_side_chat().is_none());
        assert_eq!(rpc.count("wb_overview"), 0);
        workspace.side.side_chat_fixture_runs = Some(rpc.runs_at(original));
        workspace.side.open = true;
        workspace.sync_side_chat(window, cx);
        assert!(workspace.waiting_side_chat().is_none());
        let chat = workspace.open_side_chat().unwrap();
        assert_ne!(chat.entity_id(), old_id);
        chat.read_with(cx, |chat, cx| {
            assert_eq!(chat.input().read(cx).value().as_ref(), "local draft")
        });
    });
    cx.run_until_parked();
    assert_eq!(rpc.count("wb_overview"), 1);
    rpc.poll("local-side", "parent");
    cx.run_until_parked();
    view.read_with(cx, |workspace, cx| {
        assert!(workspace.open_side_chat().unwrap().read(cx).can_command())
    });
}

/// A file a side chat's answer names opens in the Workbench, as in its session: the side chat beside its session
/// takes the session's file chips, and one that is not shown holds none.
#[gpui_kit::test]
fn side_chat_beside_its_session_takes_the_session_file_chips(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    cx.update(gpui_kit::init);
    let rpc = Rpc::default();
    let valid = Rc::new(Cell::new(true));
    let (workspace, cx) = cx.add_window_view(|window, cx| workspace(window, cx, &rpc, "machine", valid));
    workspace.update_in(cx, |workspace, window, cx| {
        let chat = cx.new(|cx| {
            SideChat::new(
                summary("side", "parent"),
                "Parent".into(),
                rpc.runs("machine"),
                window,
                cx,
            )
        });
        workspace.bind_side_chat("parent".into(), "side".into(), chat.clone(), window, cx);
        workspace.side.open = true;
        workspace.side.side_chat_visible = true;
        workspace.sync_side_chat(window, cx);
        assert!(
            chat.read(cx).test_has_files(),
            "the shown side chat draws its session's file chips"
        );
        workspace.side.side_chat_visible = false;
        workspace.sync_side_chat(window, cx);
        assert!(!chat.read(cx).test_has_files(), "a hidden side chat holds no chips");
    });
}

/// Esc in a side chat's message editor that dictates stops the dictation and keeps the editor; the next Esc leaves it.
/// The handler runs inside the side chat's update, and stopping redraws that same side chat, so the stop must reach
/// the workspace after the update, not inside it.
#[gpui_kit::test]
fn escape_in_a_dictating_side_editor_stops_the_dictation_then_leaves_the_editor(cx: &mut TestAppContext) {
    use crate::code::Block;
    use crate::voice::mic::{Field, Mic};
    let _agents = crate::code_run::fixture_agents(vec![]);
    cx.update(gpui_kit::init);
    let rpc = Rpc::default();
    let valid = Rc::new(Cell::new(true));
    let (workspace, cx) = cx.add_window_view(|window, cx| workspace(window, cx, &rpc, "machine", valid));
    let chat = workspace.update_in(cx, |workspace, window, cx| {
        let chat = cx.new(|cx| {
            SideChat::new(
                summary("side", "parent"),
                "Parent".into(),
                rpc.runs("machine"),
                window,
                cx,
            )
        });
        workspace.bind_side_chat("parent".into(), "side".into(), chat.clone(), window, cx);
        chat
    });
    chat.update_in(cx, |chat, window, cx| {
        chat.test_set_blocks(vec![Block::User {
            seq: 5,
            at: 110,
            text: "old question".into(),
            from: None,
            rewound: false,
            images: 0,
            image_data: vec![],
        }]);
        chat.start_edit(5, window, cx);
    });
    cx.run_until_parked();
    let input = chat.read_with(cx, |chat, _| chat.test_editor().unwrap());
    workspace.update(cx, |workspace, _| {
        workspace.dictation.mic = Mic::Listening;
        workspace.dictation.side = Some(chat.downgrade());
        workspace.dictation.field = Field::Editor;
        workspace.dictation.target = Some(input);
    });
    chat.update_in(cx, |chat, window, cx| chat.editor_escape(window, cx));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.dictation.mic, Mic::Idle, "the editor's dictation stopped")
    });
    chat.read_with(cx, |chat, _| {
        assert!(chat.test_editor().is_some(), "the first Esc keeps the editor")
    });
    chat.update_in(cx, |chat, window, cx| chat.editor_escape(window, cx));
    cx.run_until_parked();
    chat.read_with(cx, |chat, _| {
        assert!(chat.test_editor().is_none(), "the next Esc leaves the editor")
    });
}
