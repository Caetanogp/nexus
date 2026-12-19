//! A bot's page in a window over a Gateway whose answers the test sets.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::{
    AppContext, Entity, KeyDownEvent, KeyUpEvent, Keystroke, PlatformInput, TestAppContext, VisualTestContext, px, size,
};
use nexus_desktop_models::bots::{Bots, BotsGateway};
use nexus_desktop_services::gateway_call::{DetailedRequest, Verb};
use nexus_workbench::agent_models::Model;
use nexus_workbench::event::{Effort, SessionAgent};
use serde_json::{Value, json};

use super::BotPage;
use super::composer::ComposerLinks;
use super::stash::StashLinks;

pub const CHAT: &str = "/v1/bots/bot_a/sessions/bss_1";
pub const MESSAGES: &str = "/v1/bots/bot_a/sessions/bss_1/messages";

/// Answers each call with what is set for its path, at once. A path with no answer fails.
#[derive(Default)]
pub struct Gateway {
    answers: RefCell<HashMap<String, Value>>,
    /// Paths Gateway refuses, with the status.
    refused: RefCell<HashMap<String, u16>>,
    pub sent: RefCell<Vec<(Verb, String, Option<Value>)>>,
}

impl Gateway {
    pub fn set(&self, path: &str, answer: Value) {
        self.answers.borrow_mut().insert(path.into(), answer);
    }

    /// Gateway answers `path` with `status`, as it does a session the person may not read.
    pub fn refuse(&self, path: &str, status: u16) {
        self.refused.borrow_mut().insert(path.into(), status);
    }

    /// The paths asked for, in order.
    pub fn paths(&self) -> Vec<String> {
        self.sent.borrow().iter().map(|(_, path, _)| path.clone()).collect()
    }

    pub fn unset(&self, path: &str) {
        self.answers.borrow_mut().remove(path);
    }

    fn request(&self, verb: Verb, path: String, body: Option<Value>) -> DetailedRequest {
        let answer = self.answers.borrow().get(&path).cloned();
        let refused = self.refused.borrow().get(&path).copied();
        self.sent.borrow_mut().push((verb, path, body));
        Box::pin(async move {
            if let Some(status) = refused {
                return Err(nexus_client::error::CoreError {
                    status,
                    message: "Not found.".into(),
                    code: None,
                    interval: None,
                    details: None,
                }
                .into());
            }
            answer.ok_or_else(|| nexus_client::error::Transport::Other("The message did not go.".into()).into())
        })
    }

    /// The texts sent to the bot.
    pub fn messages(&self) -> Vec<String> {
        self.sent
            .borrow()
            .iter()
            .filter(|(verb, path, _)| *verb == Verb::Post && path == MESSAGES)
            .filter_map(|(_, _, body)| body.as_ref()?["text"].as_str().map(str::to_string))
            .collect()
    }
}

impl BotsGateway for Gateway {
    fn read(&self, path: String) -> DetailedRequest {
        self.request(Verb::Get, path, None)
    }

    fn write_keyed(&self, verb: Verb, path: String, body: Option<Value>, _key: String) -> DetailedRequest {
        self.request(verb, path, body)
    }
}

/// The bot `bot_a`, paused for `reason` when there is one.
pub fn bot(reason: Option<&str>) -> Value {
    json!({
        "id": "bot_a", "kind": "custom", "name": "Shepherd", "job": "Watches CI.", "ownerKind": "person",
        "agent": "claude", "runsOn": "cloud", "projects": [], "skills": [], "connectors": [], "audience": "projects",
        "trust": "ask_first", "limits": { "runsPerHour": 20, "maxWorkers": 2 },
        "grants": { "merge": false, "deploy": false }, "paused": reason.is_some(), "pausedReason": reason,
        "skippedCount": 0, "createdAt": "2026-12-01T00:00:00Z", "updatedAt": "2026-12-01T00:00:00Z"
    })
}

pub fn card(id: &str, status: &str, message: Option<&str>) -> Value {
    json!({
        "id": id, "botId": "bot_a", "status": status, "queuedAt": "2026-12-12T12:00:00Z", "message": message,
        "botSessionId": "bss_1", "sessions": []
    })
}

/// The page of `bot` on its chat with `cards` (newest first), drawn.
pub fn open(
    cx: &mut TestAppContext,
    bot: Value,
    cards: Vec<Value>,
) -> (Entity<BotPage>, Rc<Gateway>, &mut VisualTestContext) {
    let gateway = Rc::new(Gateway::default());
    open_on(cx, gateway, bot, cards)
}

/// [`open`] over `gateway`, which may hold more answers.
pub fn open_on(
    cx: &mut TestAppContext,
    gateway: Rc<Gateway>,
    bot: Value,
    cards: Vec<Value>,
) -> (Entity<BotPage>, Rc<Gateway>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::Theme(crate::palette::Palette::solid_for(false)));
    });
    gateway.set("/v1/bots", json!({ "bots": [bot] }));
    gateway.set("/v1/bots/bot_a/runs", json!({ "runs": [] }));
    gateway.set("/v1/bots/bot_a/sessions", json!({ "id": "bss_1", "botId": "bot_a" }));
    gateway.set(CHAT, json!({ "session": { "id": "bss_1" }, "runs": cards }));
    let bots = cx.new(|_| Bots::default());
    let calls = gateway.clone() as Rc<dyn BotsGateway>;
    bots.update(cx, |bots, cx| bots.enter("acme".into(), calls, cx));
    cx.run_until_parked();
    let (page, cx) = cx.add_window_view(|_, cx| BotPage::new(bots, "bot_a".into(), "Acme".into(), cx));
    cx.simulate_resize(size(px(1400.), px(900.)));
    cx.update(|window, _| window.activate_window());
    draw(cx);
    (page, gateway, cx)
}

/// Press `key` as the platform does: GPUI's `simulate_keystrokes` also types a newline for Enter, which a real Enter
/// that ran its binding does not.
pub fn press(cx: &mut VisualTestContext, key: &'static str) {
    let Ok(keystroke) = Keystroke::parse(key) else {
        panic!("not a key: {key}");
    };
    cx.update(|window, cx| {
        let down = KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        };
        window.dispatch_event(PlatformInput::KeyDown(down), cx);
        window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
    });
}

fn model(id: &str, name: &str) -> Model {
    Model {
        id: id.into(),
        name: name.into(),
        efforts: vec![Effort::Low, Effort::High],
        synthetic_default: false,
        resolved_id: None,
        fast: false,
    }
}

/// [`open`] with the window's links: Claude Code lists Opus 5.5 and Sonnet 5.5, Codex lists GPT-6.3-Astra, and
/// nothing is stashed.
pub fn linked(
    cx: &mut TestAppContext,
    bot: Value,
    cards: Vec<Value>,
) -> (Entity<BotPage>, Rc<Gateway>, &mut VisualTestContext) {
    let (page, gateway, cx) = open(cx, bot, cards);
    let links = ComposerLinks {
        mic: Rc::new(|_, _| None),
        catalog: Rc::new(|agent, _| match agent {
            SessionAgent::Claude => vec![
                model("claude-opus-5-5", "Opus 5.5"),
                model("claude-sonnet-5-5", "Sonnet 5.5"),
            ],
            SessionAgent::Codex => vec![model("gpt-6.3-astra", "GPT-6.3-Astra")],
            _ => Vec::new(),
        }),
        stash: StashLinks {
            list: Rc::new(|_| Vec::new()),
            take: Rc::new(|_, _, _| None),
            drop: Rc::new(|_, _| {}),
        },
    };
    page.update(cx, |page, cx| page.set_composer_links(links, cx));
    draw(cx);
    (page, gateway, cx)
}

pub fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} shows"));
    cx.simulate_click(bounds.center(), Default::default());
    draw(cx);
}

pub fn draw(cx: &mut VisualTestContext) {
    // The dock measures itself while it draws, so the frame after it has its room.
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
    }
    cx.run_until_parked();
}
