//! The Commands pane's tabs: which one holds a command, and moving one between them.
use super::{SharedTerminals, Tab};
use crate::palette::{Palette, ThemeChoice};
use core::prelude::v1::test;
use futures::channel::oneshot;
use gpui_kit::*;
use serde_json::{Value, json};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

type Call = (String, Value, oneshot::Sender<Result<Value, String>>);

struct Host(Entity<SharedTerminals>);
impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(680.)).h(px(400.)).child(self.0.clone())
    }
}

fn command(id: &str, status: &str, waits: bool) -> Value {
    json!({"id": id, "name": "", "command": id, "cwd": "/fixture", "status": status, "owner": "agent",
        "private": false, "exitCode": null, "createdAt": 1_000, "waits": waits})
}

#[test]
fn move_sends_a_command_to_the_other_tab_and_says_what_happens() {
    let (waits, tip) = super::tabs::move_action(true);
    assert!(!waits, "a command the agent waits on goes to Background");
    assert!(tip.starts_with("Move to Background\n"), "{tip}");
    let (waits, tip) = super::tabs::move_action(false);
    assert!(waits, "a command in Background comes back to Active");
    assert!(tip.starts_with("Move to Active\n"), "{tip}");
}

#[gpui_kit::test]
fn a_command_the_agent_does_not_wait_on_shows_in_background_until_the_person_moves_it(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let data = std::env::temp_dir().join(format!("nexus-commands-tabs-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&data).unwrap();
    let (runner, _events) = crate::code_run::test_runner(data.clone(), "scope");
    let calls: Arc<Mutex<Vec<Call>>> = Arc::default();
    let made = calls.clone();
    runner.fixture_terminal(move |_, op, args, _| {
        let (answer, receive) = oneshot::channel();
        made.lock().unwrap().push((op.to_string(), args, answer));
        receive
    });
    let take = |op: &str| {
        let mut calls = calls.lock().unwrap();
        let at = calls
            .iter()
            .position(|(made, ..)| made == op)
            .expect("the call was made");
        calls.remove(at)
    };
    let (host, cx) = cx.add_window_view(|window, cx| {
        cx.set_global(crate::pages::Theme(Palette::for_choice(
            ThemeChoice::Light,
            WindowAppearance::Light,
        )));
        Host(cx.new(|cx| {
            let mut view = SharedTerminals::new(Rc::new(runner), "session".into(), window, cx);
            view.history_allowed = true;
            view
        }))
    });
    let view = host.read_with(cx, |host, _| host.0.clone());
    cx.run_until_parked();
    let mut shell = command("shell", "running", true);
    shell["interactive"] = json!(true);
    let answer = take("list").2;
    answer
        .send(Ok(json!([
            command("tests", "running", true),
            command("server", "running", false),
            // A request for a server still needs the person.
            command("ask", "awaitingUser", false),
            command("done", "completed", false),
            shell,
        ])))
        .unwrap();
    cx.run_until_parked();
    let in_tab = |cx: &mut VisualTestContext, tab: Tab| {
        view.update(cx, |view, _| {
            view.tab = tab;
            let mut ids = view.visible_ids();
            ids.sort();
            ids
        })
    };
    assert_eq!(in_tab(cx, Tab::Active), ["ask", "shell", "tests"]);
    assert_eq!(in_tab(cx, Tab::Background), ["server"]);
    assert_eq!(in_tab(cx, Tab::History), ["done"]);

    // Follow agent opens the tab that holds the command.
    view.update(cx, |view, cx| {
        view.select_execution("server", cx);
        assert_eq!(view.tab, Tab::Background);
        view.perform("move", json!({"id": "server", "waits": true}), cx);
    });
    let (_, args, answer) = take("move");
    assert_eq!(args, json!({"id": "server", "waits": true}));
    answer.send(Ok(command("server", "running", true))).unwrap();
    cx.run_until_parked();
    view.update(cx, |view, cx| view.drain_receipts(cx));
    assert!(in_tab(cx, Tab::Background).is_empty());
    assert_eq!(in_tab(cx, Tab::Active), ["ask", "server", "shell", "tests"]);
    let _ = std::fs::remove_dir_all(&data);
}

#[test]
fn each_tab_says_what_it_holds() {
    let tips: std::collections::HashSet<_> = Tab::ALL.iter().map(|tab| tab.tip()).collect();
    assert_eq!(tips.len(), 3);
    assert!(Tab::Background.tip().contains("does not wait"));
}
