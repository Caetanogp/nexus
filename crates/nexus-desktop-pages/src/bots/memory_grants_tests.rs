//! The Overview's Project memory: each project the bot may use with its access, the empty state, and no section where
//! Gateway keeps no grants or the flag is off.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use serde_json::json;

use super::super::fixture::{Gateway, bot, draw, open_on};
use super::super::{BotPage, Tab};
use crate::bot_new::ProjectChoice;

const GRANTS: &str = "/v1/bots/bot_a/memory/grants";

/// The bot's Overview over `gateway`, with the section on or off (`on`) and the person's one project, Web App.
fn overview(
    cx: &mut TestAppContext,
    gateway: Rc<Gateway>,
    on: bool,
) -> (Entity<BotPage>, Rc<Gateway>, &mut VisualTestContext) {
    let (page, gateway, cx) = open_on(cx, gateway, bot(None), Vec::new());
    cx.update(|_, cx| cx.set_reduce_motion(true));
    page.update(cx, |page, cx| {
        page.memory_grants_on = on;
        let web = ProjectChoice {
            id: "web".into(),
            name: "Web App".into(),
            repos: Vec::new(),
        };
        page.set_projects(vec![web], cx);
        page.set_tab(Tab::Overview, cx);
    });
    draw(cx);
    (page, gateway, cx)
}

fn shows(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    draw(cx);
    cx.debug_bounds(selector).is_some()
}

#[gpui_kit::test]
fn each_project_shows_with_its_access_and_a_listed_one_opens(cx: &mut TestAppContext) {
    let gateway = Rc::new(Gateway::default());
    gateway.set(
        GRANTS,
        json!({ "grants": [
            { "botId": "bot_a", "projectId": "web", "read": true, "write": true },
            { "botId": "bot_a", "projectId": "prj_hidden", "read": true, "write": false }
        ]}),
    );
    let (page, _, cx) = overview(cx, gateway, true);
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let seen = opened.clone();
    page.update(cx, |page, _| {
        page.set_open_project(Rc::new(move |id, _, _| seen.borrow_mut().push(id.to_string())))
    });
    draw(cx);
    assert!(shows(cx, "bot-memory-grants"));
    assert!(shows(cx, "bot-memory-grant-0"));
    assert!(
        shows(cx, "bot-memory-grant-1"),
        "a project not in the list shows by its id"
    );
    for selector in ["bot-memory-grant-0", "bot-memory-grant-1"] {
        let bounds = cx.debug_bounds(selector).expect("the row shows");
        cx.simulate_click(bounds.center(), Default::default());
        draw(cx);
    }
    assert_eq!(*opened.borrow(), ["web"], "only the listed project opens");
}

#[gpui_kit::test]
fn a_bot_with_no_grant_says_so(cx: &mut TestAppContext) {
    let gateway = Rc::new(Gateway::default());
    gateway.set(GRANTS, json!({ "grants": [] }));
    let (_, _, cx) = overview(cx, gateway, true);
    assert!(shows(cx, "bot-memory-grants-empty"));
}

#[gpui_kit::test]
fn a_gateway_without_grants_shows_no_section(cx: &mut TestAppContext) {
    let gateway = Rc::new(Gateway::default());
    gateway.refuse(GRANTS, 404);
    let (_, gateway, cx) = overview(cx, gateway, true);
    assert!(gateway.paths().iter().any(|path| path == GRANTS), "it was read");
    assert!(!shows(cx, "bot-memory-grants"));
}

#[gpui_kit::test]
fn with_the_flag_off_nothing_is_read_or_shown(cx: &mut TestAppContext) {
    let gateway = Rc::new(Gateway::default());
    gateway.set(GRANTS, json!({ "grants": [] }));
    let (_, gateway, cx) = overview(cx, gateway, false);
    assert!(!shows(cx, "bot-memory-grants"));
    assert!(!gateway.paths().iter().any(|path| path == GRANTS));
}
