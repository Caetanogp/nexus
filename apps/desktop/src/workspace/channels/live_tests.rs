//! Explicit loopback test for an empty Board. No saved account or real credential is involved.
use super::{AccountGateway, Board, Channels, Session, runtime};
use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use nexus_board_client::NewMessage;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn wait_for(cx: &mut VisualTestContext, step: &str, mut done: impl FnMut(&mut VisualTestContext) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {step}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn click(cx: &mut VisualTestContext, name: &'static str) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let button = cx.debug_bounds(name).unwrap_or_else(|| panic!("{name} did not render"));
    cx.simulate_click(button.center(), Modifiers::none());
    cx.run_until_parked();
}

fn type_text(cx: &mut VisualTestContext, view: &Entity<Channels>, text: &str) {
    view.update_in(cx, |view, window, cx| {
        view.input.update(cx, |input, cx| input.focus(window, cx));
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_input(text);
    cx.run_until_parked();
    view.read_with(cx, |view, cx| assert_eq!(view.input.read(cx).value().to_string(), text));
}

fn board_window(cx: &mut TestAppContext) -> (Entity<Channels>, &mut VisualTestContext, String) {
    // The network tasks wake the UI from the app's Tokio runtime.
    cx.executor().allow_parking();
    let port: u16 = std::env::var("BOARD_TEST_PORT")
        .expect("BOARD_TEST_PORT")
        .parse()
        .expect("port");
    let url = format!("http://127.0.0.1:{port}/w/ten_local");
    let session = Session {
        gateway: AccountGateway::fixture(Arc::new(crate::gateway::Gateway::start().0)),
        board: Board::new(&url, "local-fixture").expect("local board"),
        name: "Test".into(),
        intro_key: "test board".into(),
        people: [("usr_peer".into(), "Teammate".into())].into(),
        actor: "nexus:user:usr_desktop".into(),
    };
    super::init_test_window(cx);
    let (view, cx) = cx.add_window_view(|window, cx| Channels::new(Some(session), window, cx));
    cx.simulate_resize(size(px(1320.), px(840.)));
    wait_for(cx, "directory and account settings", |cx| {
        view.read_with(cx, |v, _| !v.loading && !v.link.expanded)
    });
    (view, cx, url)
}

#[gpui_kit::test]
#[ignore = "needs an empty disposable Board on BOARD_TEST_PORT"]
fn send_save_and_follow_a_thread(cx: &mut TestAppContext) {
    let (view, cx, url) = board_window(cx);
    let peer = Board::new(&url, "local-fixture").expect("local board");
    view.read_with(cx, |v, _| {
        assert_eq!(v.problem, None);
        assert!(v.directory.channels.is_empty(), "use a fresh test board")
    });
    click(cx, "board-start");
    type_text(cx, &view, "A post with a file");
    let dir = tempfile::tempdir().expect("scratch directory");
    let upload = dir.path().join("note.txt");
    let bytes = b"Board attachment\n";
    std::fs::write(&upload, bytes).expect("test attachment");
    click(cx, "board-attach");
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|_| Some(vec![upload]));
    wait_for(cx, "file upload", |cx| {
        view.read_with(cx, |v, _| v.editor.draft.files.len() == 1)
    });
    click(cx, "board-send");
    wait_for(cx, "the post", |cx| view.read_with(cx, |v, _| v.roots.len() == 1));
    let root = view.read_with(cx, |v, _| {
        let message = &v.roots[0].message;
        assert_eq!(message.text, "A post with a file");
        assert_eq!(message.attachments[0].name, "note.txt");
        message.id.clone()
    });

    click(cx, "board-download");
    wait_for(cx, "save dialog", |cx| cx.did_prompt_for_new_path());
    let saved = dir.path().join("saved.txt");
    cx.simulate_new_path_selection(|_| Some(saved.clone()));
    wait_for(cx, "saved bytes", |_| {
        std::fs::read(&saved).is_ok_and(|data| data == bytes)
    });

    click(cx, "board-open-thread");
    wait_for(cx, "open thread", |cx| view.read_with(cx, |v, _| v.thread.len() == 1));
    type_text(cx, &view, "My reply");
    click(cx, "board-refresh");
    wait_for(cx, "restored thread", |cx| {
        view.read_with(cx, |v, _| !v.loading && v.thread.len() == 1)
    });
    view.read_with(cx, |v, cx| assert_eq!(v.input.read(cx).value().to_string(), "My reply"));
    click(cx, "board-send");
    wait_for(cx, "first reply", |cx| view.read_with(cx, |v, _| v.thread.len() == 2));
    runtime()
        .block_on(peer.post(&NewMessage::reply(&root, "Second client")))
        .expect("peer reply");
    wait_for(cx, "live reply", |cx| view.read_with(cx, |v, _| v.thread.len() == 3));
    view.read_with(cx, |v, cx| {
        assert_eq!(v.thread[1].text, "My reply");
        assert_eq!(v.thread[2].text, "Second client");
        assert!(v.input.read(cx).value().is_empty());
    });
}

#[gpui_kit::test]
#[ignore = "needs a local Board with private conversations and search on BOARD_TEST_PORT"]
fn start_a_private_conversation_and_find_a_reply(cx: &mut TestAppContext) {
    let (view, cx, url) = board_window(cx);
    let peer = Board::new(&url, "local-peer").expect("teammate");
    let other = Board::new(&url, "local-other").expect("non-participant");
    click(cx, "board-new-dm");
    click(cx, "board-peer");
    click(cx, "board-submit-panel");
    wait_for(cx, "private room", |cx| {
        view.read_with(cx, |v, _| {
            !v.loading && v.destination.path.as_deref().is_some_and(|p| p.starts_with("dm/"))
        })
    });
    let path = view.read_with(cx, |v, _| {
        let path = v.destination.path.as_deref().expect("private path");
        assert_eq!(v.path_label(path), "@ Teammate");
        assert!(!v.directory.room(path).expect("private room").synced);
        path.to_owned()
    });
    type_text(cx, &view, "For our project");
    click(cx, "board-send");
    wait_for(cx, "a DM", |cx| view.read_with(cx, |v, _| v.roots.len() == 1));
    let root = view.read_with(cx, |v, _| v.roots[0].message.id.clone());
    runtime().block_on(async {
        let rooms = peer.direct_messages().await.expect("the teammate's rooms");
        assert!(rooms.iter().any(|r| r.path == path));
        peer.post(&NewMessage::reply(&root, "violet itinerary"))
            .await
            .expect("private reply");
        assert!(other.direct_messages().await.expect("other rooms").is_empty());
        assert!(
            other
                .search("violet")
                .await
                .expect("outside search")
                .messages
                .is_empty()
        );
    });
    click(cx, "board-search");
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_input("itinerary");
    cx.run_until_parked();
    click(cx, "board-submit-panel");
    wait_for(cx, "private match", |cx| {
        view.read_with(cx, |v, _| {
            v.conversations.results.as_ref().is_some_and(|r| r.messages.len() == 1)
        })
    });
    click(cx, "board-match");
    wait_for(cx, "matching thread", |cx| {
        view.read_with(cx, |v, _| v.thread.len() == 2)
    });
    click(cx, "board-refresh");
    wait_for(cx, "refreshed DM", |cx| {
        view.read_with(cx, |v, _| !v.loading && v.thread.len() == 2)
    });
    view.read_with(cx, |v, _| {
        assert_eq!(v.destination.path.as_deref(), Some(path.as_str()));
        assert_eq!(v.destination.root.as_deref(), Some(root.as_str()));
        assert_eq!(v.thread[1].text, "violet itinerary");
    });
}
