//! What a Nexus Design or Slides canvas tells the app, as it tells Nexus UI's page panel (`page-panel.tsx`).
//!
//! A canvas posts `{nexusDesign: 1, type}` to its parent frame (`canvas-runtime.ts` and `slides-runtime.ts` in
//! pages-host). Nexus UI frames the page, so it hears them. Here the page is the top document of its [`WebView`], so
//! it has no parent. [`STARTUP`] gives it one before the page's own scripts run: a `window.parent` whose
//! `postMessage` sends the messages the app acts on to a DevTools binding. They come back as
//! `Runtime.bindingCalled` events, which [`parse`] reads. On Servo the page has no binding and posts nothing.
//!
//! That parent lists those messages as `accepts`. The canvas hides each tool whose message is not on the list
//! (`parentDrops` in pages-host): a deck's Edit and Presenter view, whose work would go nowhere here. Comment
//! (`pin`) stays: a pin placed or clicked opens the comment card at the click (`page_comment_card.rs`), and the rail
//! (`page_comments.rs`) sends the threads' pins back. The parent adds the click's point to those messages. A deck's
//! Present opens the panel's full view, as Nexus UI does where full screen is refused.
//!
//! A doc has no canvas. Its script (`page_doc_comments.js`) reports the selected passage, marks the open threads'
//! passages, and says which one was clicked.
//!
//! A board's ⋯ posts `board`: Regenerate, Make 3 variants or Keep this variant. The page's own
//! scripts can post it too, so the page panel only stages it, and acts on a click in its own bar (`page_panel.rs`).
//!
//! The page's `window.nexus` bridge also posts to its parent. It still answers "unavailable" at once, as before.

use std::collections::HashSet;
use std::sync::Mutex;

use super::page_comment_anchors::{self as anchors, Anchor};
use crate::web::Startup;

/// The function the page calls with a message, as JSON text.
const BINDING: &str = "__nexusPageMessage";

/// Runs first in each document of a Nexus page. Only the top document gets a parent: a frame inside the page keeps
/// its own. Only `fullscreen`, `present`, `escape`, `ready`, `board`, `view` and the comment pins' messages go to the
/// app, so the pointer's moves cost nothing. The canvas posts `view` once the reader stops moving it. `__nexusToPage` is the way back: the app's `pins` and `focus` arrive as messages
/// from that parent, as a framed canvas hears them. Then a doc's comment script (`page_doc_comments.js`).
const SCRIPT: &str = concat!(
    r#"(function () {
  if (window.parent !== window) return;
  var name = "__nexusPageMessage";
  var wanted = { fullscreen: 1, present: 1, escape: 1, ready: 1, board: 1, view: 1, pin: 1, "pin-open": 1, "pin-cancel": 1 };
  // Where the pointer last went down, and when: a pin placed or opened by a click carries it as `point`, so the
  // app opens its comment card there.
  var pressed = null;
  window.addEventListener("pointerdown", function (event) {
    pressed = { x: Math.round(event.clientX), y: Math.round(event.clientY), at: Date.now() };
  }, true);
  var parent = {
    accepts: Object.keys(wanted),
    postMessage: function (data) {
      if (data && data.nexusDesign === 1) {
        var send = window[name];
        if (wanted[data.type] === 1 && typeof send === "function") {
          var out = data;
          if ((data.type === "pin" || data.type === "pin-open") && pressed && Date.now() - pressed.at < 1000) {
            out = Object.assign({}, data, { point: [pressed.x, pressed.y] });
          }
          try { send(JSON.stringify(out)); } catch (error) {}
        }
        return;
      }
      if (data && data.nexus === 1) {
        var error = new Error("This works only when the page is open in Nexus.");
        error.code = "unavailable";
        throw error;
      }
    }
  };
  try { Object.defineProperty(window, "parent", { value: parent, configurable: true }); } catch (error) {}
  window.__nexusToPage = function (text) {
    var event = new MessageEvent("message", { data: JSON.parse(text) });
    try { Object.defineProperty(event, "source", { value: parent }); } catch (error) {}
    window.dispatchEvent(event);
  };
})();
"#,
    include_str!("page_doc_comments.js")
);

pub(super) const STARTUP: Startup = Startup {
    source: SCRIPT,
    binding: Some(BINDING),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Design,
    Slides,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Message {
    /// The canvas's Full view button, or a deck's Present.
    FullView,
    /// Escape, with nothing on the canvas to clear.
    Escape,
    /// The canvas loaded: a design (artboards) or a deck (slides).
    Ready(Kind),
    /// A board's ⋯ asks for `ask` on `board`, its `data-id`.
    Board { ask: Ask, board: String },
    /// Where the reader is: a design's `nx-view=` or a deck's `nx-slide=` hash, which the next version opens at.
    View(String),
    /// The canvas's Comment tool placed a pin (Gateway's `PagePin`) on the board named `name`; `point` is where the
    /// click was, in the page's pixels, when a click placed it.
    Pin {
        pin: serde_json::Value,
        name: String,
        point: Option<(f32, f32)>,
    },
    /// The canvas dropped the pin it was placing.
    PinCancel,
    /// The reader clicked a thread's pin or a doc's marked passage, at `point` in the page's pixels when known.
    OpenThread(String, Option<(f32, f32)>),
    /// A doc's selection: its passage and the point under its end, in the page's pixels; `None` when it cleared.
    Selection(Option<(Anchor, (f32, f32))>),
    /// In comment mode, a drag over a doc's text: a new thread on that passage, its card under the selection's end.
    QuotePick(Anchor, (f32, f32)),
    /// The pointer went over a thread's pin, whose top right is at `point`: its preview opens there.
    PinHover(String, (f32, f32)),
    /// The pointer left thread `id`'s pin.
    PinLeave(String),
}

/// What a board's ⋯ asks for: Gateway's `PageBoardAsk` (`@nexus/kit`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ask {
    Regenerate,
    Variants,
    /// Keep a variant in place of its original. Here it goes to Nexus, as a `jsx` design's Keep does in Nexus UI.
    Keep,
}

impl Ask {
    /// Its name on the wire.
    pub(super) fn wire(self) -> &'static str {
        match self {
            Ask::Regenerate => "regenerate",
            Ask::Variants => "variants",
            Ask::Keep => "keep",
        }
    }

    /// The question the panel asks before it acts, and its button: Nexus UI's `boardConfirm`.
    pub(super) fn confirm(self, board: &str) -> (String, &'static str) {
        match self {
            Ask::Regenerate => (
                format!("Regenerate {board}? A new chat writes it again as the next version."),
                "Regenerate",
            ),
            Ask::Variants => (
                format!("Make 3 variants of {board}? A new chat adds them under it as the next version."),
                "Make 3 variants",
            ),
            Ask::Keep => (
                format!(
                    "Keep {board} in place of its original? A new chat writes the next version. The original stays in the versions."
                ),
                "Keep this variant",
            ),
        }
    }

    /// What the panel shows while Gateway opens the chat: Nexus UI's `askBoard`.
    pub(super) fn busy(self, board: &str) -> String {
        match self {
            Ask::Regenerate => format!("Asking Nexus to regenerate {board}…"),
            Ask::Variants => format!("Asking Nexus for 3 variants of {board}…"),
            Ask::Keep => format!("Asking Nexus to keep {board}…"),
        }
    }
}

/// A board's `data-id` as Gateway takes it (`board_of` in nexus-state; `BOARD_ID` in Nexus UI's `pages.ts`).
fn board_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.:-".contains(&byte))
}

/// The canvas message in a DevTools event from the page, if it is one.
pub(super) fn parse(cdp: &str) -> Option<Message> {
    let event: serde_json::Value = serde_json::from_str(cdp).ok()?;
    if event["method"] != "Runtime.bindingCalled" || event["params"]["name"] != BINDING {
        return None;
    }
    let message: serde_json::Value = serde_json::from_str(event["params"]["payload"].as_str()?).ok()?;
    if message["nexusDesign"] != 1 {
        return None;
    }
    match message["type"].as_str()? {
        "fullscreen" | "present" => Some(Message::FullView),
        "escape" => Some(Message::Escape),
        // As Nexus UI's `pages.ts`: the list the canvas names says which it is.
        "ready" if message["artboards"].is_array() => Some(Message::Ready(Kind::Design)),
        "ready" if message["slides"].is_array() => Some(Message::Ready(Kind::Slides)),
        "board" => {
            let ask = match message["ask"].as_str()? {
                "regenerate" => Ask::Regenerate,
                "variants" => Ask::Variants,
                "keep" => Ask::Keep,
                _ => return None,
            };
            let board = message["board"].as_str().filter(|board| board_id(board))?;
            Some(Message::Board {
                ask,
                board: board.to_string(),
            })
        }
        "pin" => {
            let pin = anchors::pin_of(&message["pin"])?;
            let name = message["name"]
                .as_str()
                .filter(|name| !name.trim().is_empty() && name.chars().count() <= 200)
                .or(pin["board"].as_str())?
                .to_string();
            Some(Message::Pin {
                pin,
                name,
                point: point_of(&message["point"]),
            })
        }
        "view" => {
            let hash = message["hash"].as_str().filter(|hash| view_hash(hash))?;
            Some(Message::View(hash.to_string()))
        }
        "pin-cancel" => Some(Message::PinCancel),
        "pin-open" | "quote-open" => {
            let id = message["id"].as_str().filter(|id| anchors::thread_id(id))?;
            Some(Message::OpenThread(id.to_string(), point_of(&message["point"])))
        }
        "quote" if message.get("quote").is_none() => Some(Message::Selection(None)),
        "quote" => {
            let anchor = anchors::quote_of(&message)?;
            Some(Message::Selection(Some((anchor, point_of(&message["at"])?))))
        }
        "quote-pick" => Some(Message::QuotePick(
            anchors::quote_of(&message)?,
            point_of(&message["at"])?,
        )),
        "pin-hover" => {
            let id = message["id"].as_str().filter(|id| anchors::thread_id(id))?;
            Some(Message::PinHover(id.to_string(), point_of(&message["point"])?))
        }
        "pin-leave" => {
            let id = message["id"].as_str().filter(|id| anchors::thread_id(id))?;
            Some(Message::PinLeave(id.to_string()))
        }
        _ => None,
    }
}

/// A point the page reported, `[x, y]` in its pixels: two numbers on the page, or none.
fn point_of(value: &serde_json::Value) -> Option<(f32, f32)> {
    let point = value.as_array().filter(|point| point.len() == 2)?;
    let number = |value: &serde_json::Value| {
        value
            .as_f64()
            .filter(|number| (0.0..=100_000.0).contains(number))
            .map(|number| number as f32)
    };
    Some((number(&point[0])?, number(&point[1])?))
}

/// A place the page reported, as Nexus UI's `VIEW_HASH` takes it: `nx-view=<x>,<y>,<zoom>`, then `&nx-panels=0` or `1`
/// once the reader showed or hid the panels, or `nx-slide=<n>`. The page
/// is untrusted, and the hash goes into the next version's address.
fn view_hash(hash: &str) -> bool {
    if let Some(slide) = hash.strip_prefix("nx-slide=") {
        return (1..=5).contains(&slide.len()) && slide.bytes().all(|byte| byte.is_ascii_digit());
    }
    let Some(view) = hash.strip_prefix("nx-view=") else {
        return false;
    };
    // A design adds whether the reader showed or hid its panels, once they chose.
    let view = view
        .strip_suffix("&nx-panels=0")
        .or_else(|| view.strip_suffix("&nx-panels=1"))
        .unwrap_or(view);
    let parts: Vec<&str> = view.split(',').collect();
    parts.len() == 3 && decimal(parts[0], true) && decimal(parts[1], true) && decimal(parts[2], false)
}

/// `12`, `0.25`, or with `signed` also `-12.5`.
fn decimal(text: &str, signed: bool) -> bool {
    let text = if signed {
        text.strip_prefix('-').unwrap_or(text)
    } else {
        text
    };
    let (whole, fraction) = text.split_once('.').unwrap_or((text, "0"));
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    digits(whole) && digits(fraction)
}

/// The page address `url` that opens at the place `hash` ([`view_hash`]), in place of any it named.
pub(super) fn with_view(url: &str, hash: &str) -> String {
    let base = url.split_once('#').map_or(url, |(base, _)| base);
    format!("{base}#{hash}")
}

/// The script that hands the page `message` from its parent (`pins`, `focus`), as a framed canvas hears it.
pub(super) fn to_page(message: &serde_json::Value) -> String {
    call("__nexusToPage", &message.to_string())
}

/// The script that marks a doc's open passages (`page_comment_anchors::quote_marks`).
pub(super) fn mark_quotes(marks: &serde_json::Value) -> String {
    call("__nexusMarkQuotes", &marks.to_string())
}

/// The script that turns a doc's comment mode on or off.
pub(super) fn comment_mode(on: bool) -> String {
    call("__nexusCommentMode", if on { "true" } else { "false" })
}

/// The script that brings thread `id`'s passage into view in a doc.
pub(super) fn focus_quote(id: &str) -> String {
    call("__nexusFocusQuote", id)
}

/// `name(text)`, when the page has `name`: a page whose scripts did not run, or that is not a doc, does nothing.
fn call(name: &str, text: &str) -> String {
    // A JSON string is a JavaScript string literal.
    let text = serde_json::Value::from(text).to_string();
    format!("typeof window.{name} === \"function\" && window.{name}({text})")
}

/// The pages that opened in full view, once each: a new version or a reload does not put back a full view the person
/// left. Nexus UI's `OPENED_FULL`.
#[derive(Default)]
pub(super) struct OpenedFull(HashSet<String>);

impl OpenedFull {
    /// Whether page `key` opens in full view now: the first time it is ready, and only if the person opened it.
    pub(super) fn first(&mut self, key: &str, auto: bool) -> bool {
        !auto && self.0.insert(key.to_string())
    }
}

/// [`OpenedFull`] for this run of the app, across its windows.
pub(super) fn first_full_view(key: &str, auto: bool) -> bool {
    static OPENED: Mutex<Option<OpenedFull>> = Mutex::new(None);
    let Ok(mut opened) = OPENED.lock() else {
        return false;
    };
    opened.get_or_insert_with(OpenedFull::default).first(key, auto)
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn called(name: &str, payload: serde_json::Value) -> String {
        serde_json::json!({
            "method": "Runtime.bindingCalled",
            "params": { "name": name, "payload": payload.to_string(), "executionContextId": 1 },
        })
        .to_string()
    }

    #[test]
    fn reads_the_canvas_messages_the_app_acts_on() {
        let full = called(BINDING, serde_json::json!({ "nexusDesign": 1, "type": "fullscreen" }));
        assert_eq!(parse(&full), Some(Message::FullView));
        let present = called(BINDING, serde_json::json!({ "nexusDesign": 1, "type": "present" }));
        assert_eq!(parse(&present), Some(Message::FullView));
        let escape = called(BINDING, serde_json::json!({ "nexusDesign": 1, "type": "escape" }));
        assert_eq!(parse(&escape), Some(Message::Escape));
        let design = serde_json::json!({ "nexusDesign": 1, "type": "ready", "artboards": ["Home"], "source": "ab" });
        assert_eq!(parse(&called(BINDING, design)), Some(Message::Ready(Kind::Design)));
        let deck = serde_json::json!({ "nexusDesign": 1, "type": "ready", "slides": ["Title"], "notes": [""] });
        assert_eq!(parse(&called(BINDING, deck)), Some(Message::Ready(Kind::Slides)));
    }

    #[test]
    fn reads_a_board_ask_and_refuses_a_malformed_one() {
        let board = |ask: &str, board: serde_json::Value| {
            parse(&called(
                BINDING,
                serde_json::json!({ "nexusDesign": 1, "type": "board", "ask": ask, "board": board }),
            ))
        };
        for (ask, want) in [
            ("regenerate", Ask::Regenerate),
            ("variants", Ask::Variants),
            ("keep", Ask::Keep),
        ] {
            assert_eq!(
                board(ask, "web:home.v2_b-1".into()),
                Some(Message::Board {
                    ask: want,
                    board: "web:home.v2_b-1".into()
                })
            );
        }
        // An ask Gateway does not take, and boards that are not a `data-id` it takes.
        assert_eq!(board("delete", "L1".into()), None);
        assert_eq!(board("variants", "".into()), None);
        assert_eq!(board("variants", "a b".into()), None);
        assert_eq!(board("variants", "L1\"><img>".into()), None);
        assert_eq!(board("variants", "x".repeat(65).into()), None);
        assert_eq!(board("variants", 1.into()), None);
        // The script forwards it.
        assert!(SCRIPT.contains("board: 1"));
    }

    #[test]
    fn reads_where_the_reader_is_and_refuses_a_malformed_place() {
        let view = |hash: serde_json::Value| {
            parse(&called(
                BINDING,
                serde_json::json!({ "nexusDesign": 1, "type": "view", "hash": hash }),
            ))
        };
        for hash in [
            "nx-view=-12.5,40,0.25",
            "nx-view=0,0,1",
            "nx-view=0,0,1&nx-panels=0",
            "nx-view=0,0,1&nx-panels=1",
            "nx-slide=3",
        ] {
            assert_eq!(view(hash.into()), Some(Message::View(hash.into())), "{hash}");
        }
        // The same shapes Nexus UI's `designMessage` refuses: the hash goes into the next version's address.
        for hash in [
            "nx-view=1,2,3&evil",
            "nx-view=1,2,3&nx-panels=2",
            "nx-view=1,2,3&nx-panels=0&nx-panels=1",
            "nx-slide=3&nx-panels=0",
            "javascript:alert(1)",
            "nx-view=1,2",
            "nx-view=1,2,-3",
            "nx-view=1,2,.5",
            "nx-view=a,2,3",
            "nx-slide=",
            "nx-slide=123456",
        ] {
            assert_eq!(view(hash.into()), None, "{hash}");
        }
        assert_eq!(view(7.into()), None);
        // The script forwards it.
        assert!(SCRIPT.contains("view: 1"));
    }

    #[test]
    fn the_next_version_opens_at_the_kept_place() {
        let signed = "https://pag-1.example.test/?v=4&exp=1&sig=ab";
        assert_eq!(
            with_view(signed, "nx-view=1,2,0.5"),
            format!("{signed}#nx-view=1,2,0.5")
        );
        // A place the address named already gives way to the kept one.
        assert_eq!(
            with_view(&format!("{signed}#nx-view=9,9,9"), "nx-slide=2"),
            format!("{signed}#nx-slide=2")
        );
    }

    #[test]
    fn ignores_everything_else() {
        // Another binding, another event, a reply, and text that is not JSON.
        let other = called("other", serde_json::json!({ "nexusDesign": 1, "type": "fullscreen" }));
        assert_eq!(parse(&other), None);
        assert_eq!(parse(r#"{"method":"Page.loadEventFired","params":{}}"#), None);
        assert_eq!(parse(r#"{"id":4,"result":{}}"#), None);
        assert_eq!(parse("not json"), None);
        // Not the canvas's, a message the app does not act on, and a ready that names no boards or slides.
        let plain = called(BINDING, serde_json::json!({ "type": "fullscreen" }));
        assert_eq!(parse(&plain), None);
        let pointer = called(
            BINDING,
            serde_json::json!({ "nexusDesign": 1, "type": "pointer", "at": [1, 2] }),
        );
        assert_eq!(parse(&pointer), None);
        let bare = called(BINDING, serde_json::json!({ "nexusDesign": 1, "type": "ready" }));
        assert_eq!(parse(&bare), None);
        let event = serde_json::json!({
            "method": "Runtime.bindingCalled",
            "params": { "name": BINDING, "payload": "{" },
        });
        assert_eq!(parse(&event.to_string()), None);
    }

    #[test]
    fn a_page_opens_in_full_view_once_and_only_when_the_person_opened_it() {
        let mut opened = OpenedFull::default();
        // The app opened it beside a running chat: not now, and that does not use up its once.
        assert!(!opened.first("/app/acme/pages/p1", true));
        assert!(opened.first("/app/acme/pages/p1", false));
        // A reload or a new version is ready again: it stays as the person left it.
        assert!(!opened.first("/app/acme/pages/p1", false));
        assert!(opened.first("/app/acme/pages/p2", false));
    }

    #[test]
    fn the_script_names_the_binding() {
        assert!(SCRIPT.contains(BINDING));
        assert_eq!(STARTUP.binding, Some(BINDING));
    }

    #[test]
    fn a_pin_placed_or_opened_carries_the_clicks_point() {
        assert!(SCRIPT.contains(r#"window.addEventListener("pointerdown""#));
        assert!(SCRIPT.contains(r#"(data.type === "pin" || data.type === "pin-open") && pressed"#));
        // A doc's pin says where it was clicked.
        assert!(SCRIPT.contains(r#"send({ type: "pin-open", id: spot.id, point:"#));
    }

    #[test]
    fn the_parent_lists_exactly_what_it_forwards() {
        // The canvas hides a tool whose message is not on the list: Edit, Comment and Presenter view here.
        assert!(SCRIPT.contains("accepts: Object.keys(wanted)"));
        assert!(SCRIPT.contains(
            r#"wanted = { fullscreen: 1, present: 1, escape: 1, ready: 1, board: 1, view: 1, pin: 1, "pin-open": 1, "pin-cancel": 1 }"#
        ));
    }

    #[test]
    fn reads_the_comment_messages() {
        let message = |payload: serde_json::Value| parse(&called(BINDING, payload));
        let pin = serde_json::json!({ "board": "L1", "x": 4, "y": 5, "layer": "Hero" });
        assert_eq!(
            message(serde_json::json!({ "nexusDesign": 1, "type": "pin", "pin": pin, "name": "Home" })),
            Some(Message::Pin {
                pin: pin.clone(),
                name: "Home".into(),
                point: None
            })
        );
        // No name: the board's.
        assert_eq!(
            message(serde_json::json!({ "nexusDesign": 1, "type": "pin", "pin": pin })),
            Some(Message::Pin {
                pin: pin.clone(),
                name: "L1".into(),
                point: None
            })
        );
        // The click's point, beside the pin: the card opens there.
        assert_eq!(
            message(serde_json::json!({ "nexusDesign": 1, "type": "pin", "pin": pin, "point": [320, 140] })),
            Some(Message::Pin {
                pin: pin.clone(),
                name: "L1".into(),
                point: Some((320., 140.))
            })
        );
        // A point that is not two numbers on the page is dropped, not the pin.
        for point in [
            serde_json::json!([1]),
            serde_json::json!([-4, 2]),
            serde_json::json!(["1", 2]),
            serde_json::json!({ "x": 1 }),
        ] {
            assert_eq!(
                message(serde_json::json!({ "nexusDesign": 1, "type": "pin", "pin": pin, "point": point })),
                Some(Message::Pin {
                    pin: pin.clone(),
                    name: "L1".into(),
                    point: None
                })
            );
        }
        let bad = serde_json::json!({ "board": "L1", "x": 4, "y": 5, "body": "x" });
        assert_eq!(
            message(serde_json::json!({ "nexusDesign": 1, "type": "pin", "pin": bad })),
            None
        );
        assert_eq!(
            message(serde_json::json!({ "nexusDesign": 1, "type": "pin-cancel" })),
            Some(Message::PinCancel)
        );
        for kind in ["pin-open", "quote-open"] {
            assert_eq!(
                message(serde_json::json!({ "nexusDesign": 1, "type": kind, "id": "pcm_a" })),
                Some(Message::OpenThread("pcm_a".into(), None))
            );
            assert_eq!(
                message(serde_json::json!({ "nexusDesign": 1, "type": kind, "id": "pcm_a", "point": [8, 9.5] })),
                Some(Message::OpenThread("pcm_a".into(), Some((8., 9.5))))
            );
            assert_eq!(
                message(serde_json::json!({ "nexusDesign": 1, "type": kind, "id": "../x" })),
                None
            );
        }
        let quote = serde_json::json!({ "nexusDesign": 1, "type": "quote", "quote": "p99", "prefix": "The ",
                                        "suffix": "", "at": [120, 48] });
        assert_eq!(
            message(quote),
            Some(Message::Selection(Some((
                Anchor::Quote {
                    quote: "p99".into(),
                    prefix: "The ".into(),
                    suffix: "".into()
                },
                (120., 48.)
            ))))
        );
        assert_eq!(
            message(serde_json::json!({ "nexusDesign": 1, "type": "quote" })),
            Some(Message::Selection(None))
        );
        // Comment mode: a drag picks a passage, and a pin's hover asks for its preview.
        let pick = serde_json::json!({ "nexusDesign": 1, "type": "quote-pick", "quote": "p99", "at": [120, 48] });
        assert_eq!(
            message(pick),
            Some(Message::QuotePick(
                Anchor::Quote {
                    quote: "p99".into(),
                    prefix: "".into(),
                    suffix: "".into()
                },
                (120., 48.)
            ))
        );
        assert_eq!(
            message(serde_json::json!({ "nexusDesign": 1, "type": "quote-pick", "quote": " ", "at": [1, 2] })),
            None
        );
        assert_eq!(
            message(serde_json::json!({ "nexusDesign": 1, "type": "pin-hover", "id": "pcm_a", "point": [30, 40] })),
            Some(Message::PinHover("pcm_a".into(), (30., 40.)))
        );
        assert_eq!(
            message(serde_json::json!({ "nexusDesign": 1, "type": "pin-hover", "id": "pcm_a" })),
            None
        );
        assert_eq!(
            message(serde_json::json!({ "nexusDesign": 1, "type": "pin-leave", "id": "pcm_a" })),
            Some(Message::PinLeave("pcm_a".into()))
        );
    }

    #[test]
    fn comment_mode_keeps_the_page_from_its_clicks() {
        assert!(SCRIPT.contains("window.__nexusCommentMode = function"));
        assert!(SCRIPT.contains(r#"document.addEventListener(name, swallow, true)"#));
        // A point comment is on board "page", named by what was clicked.
        assert!(SCRIPT.contains(r#"var BOARD = "page";"#));
        assert!(SCRIPT.contains(r#"send({ type: "pin", pin: pin, name: pin.layer"#));
    }

    #[test]
    fn comment_mode_picks_a_designs_comment_tool() {
        // The canvas's contract (`canvas-runtime.ts` in pages-host): its tool on the root, C for Comment, V for Select.
        assert!(SCRIPT.contains(r#"document.documentElement.getAttribute("data-nx-tool")"#));
        assert!(SCRIPT.contains(r#"var key = on ? "c" : "v";"#));
        assert!(SCRIPT.contains(r#"code: on ? "KeyC" : "KeyV""#));
        // Before the doc's own mode, which a design never has.
        let mode = SCRIPT.find("window.__nexusCommentMode = function").unwrap();
        let tool = SCRIPT[mode..].find("canvasTool(on);").unwrap();
        let doc = SCRIPT[mode..].find("mode = on && !!root();").unwrap();
        assert!(tool < doc);
    }

    #[test]
    fn the_app_calls_the_page_with_json_text() {
        let script = to_page(&serde_json::json!({ "id": "a\"b" }));
        assert_eq!(
            script,
            r#"typeof window.__nexusToPage === "function" && window.__nexusToPage("{\"id\":\"a\\\"b\"}")"#
        );
        assert!(focus_quote("pcm_a").ends_with(r#"window.__nexusFocusQuote("pcm_a")"#));
        // The page has the functions the app calls.
        for name in ["__nexusToPage", "__nexusMarkQuotes", "__nexusFocusQuote"] {
            assert!(SCRIPT.contains(&format!("window.{name} = function")), "{name}");
        }
    }
}
