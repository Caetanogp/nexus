//! `NEXUS_DEBUG_DRIVER=<port>`, debug builds only: a QA runner drives the app by name, not by pixel, the same on
//! Linux, macOS and Windows. It is the shape of WebDriver and Playwright: a local socket, a command per line, the
//! app's accessibility tree to find things by role and label, and the app's own actions to act on them.
//!
//! The socket is loopback TCP on 127.0.0.1: the one local socket std has on all three systems (std has no named
//! pipes, and no Unix sockets on Windows). Port 0 takes a free port; the log line says which. Any local process can
//! connect, so this module is compiled out of release builds (`services/mod.rs`), and unset it opens nothing.
//!
//! One JSON object per line in, one per line out:
//!
//! - `{"cmd":"tree"}`: `{"ok":true,"tree":{...}}`, the front window's AccessKit tree (`Window::debug_a11y_tree_json`).
//!   The first call turns the tree on (`Window::force_a11y_active`) and waits for the frame that builds it.
//! - `{"cmd":"actions"}`: `{"ok":true,"actions":["workspace::NewChat",...]}`, every registered action's name.
//! - `{"cmd":"action","name":"workspace::ToggleSidebar"}`, with an optional `"data"` object for an action that takes
//!   fields: dispatched to the front window's focused element, as its key would be. `available` says whether a
//!   handler on that path, or a global one, takes it.
//! - `{"cmd":"keys","keys":"tab ctrl-a escape"}`: each keystroke, in order, as if pressed: `{"ok":true}`.
//! - `{"cmd":"type","text":"Triage"}`: each character as a key press, so it lands in the focused text field.
//! - `{"cmd":"click","x":120,"y":415}`: a left click at that point of the window, in logical pixels.
//! - `{"cmd":"inspector"}`: opens or closes GPUI's element inspector on the front window (`ui/inspector.rs`). While it
//!   picks, a `click` selects the element under the point instead of pressing it.
//!
//! The input commands go through the window's own event dispatch, never the system's: they reach only this app,
//! so a runner can type and click in a headless sandbox while the person uses their own desktop.
//!
//! Anything else answers `{"ok":false,"error":{"code":"...","message":"..."}}`: `bad_request`, `unknown_command`,
//! `unknown_action`, `bad_action`, `no_window` or `no_tree`.

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};
use gpui_kit::{
    AnyWindowHandle, App, AsyncApp, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PlatformInput, point, px,
};
use serde_json::{Value, json};

/// A line, and where its answer goes.
type Request = (String, oneshot::Sender<String>);

#[derive(Debug, PartialEq)]
enum Command {
    Tree,
    Actions,
    Action { name: String, data: Option<Value> },
    Keys(Vec<Keystroke>),
    Type(String),
    Click { x: f32, y: f32 },
    Inspector,
}

/// Opens the socket when `NEXUS_DEBUG_DRIVER` names a port. Unset, it does nothing.
pub fn start(cx: &mut App) {
    let Some(value) = crate::config::debug_driver_port() else {
        return;
    };
    let Ok(port) = value.trim().parse::<u16>() else {
        log::warn!("debug driver: {value:?} is not a port: the driver is off");
        return;
    };
    let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, port)) {
        Ok(listener) => listener,
        Err(error) => {
            log::warn!("debug driver: 127.0.0.1:{port}: {error}: the debug driver is off");
            return;
        }
    };
    if let Ok(address) = listener.local_addr() {
        log::info!("debug driver listening on {address}");
    }
    let (requests, mut incoming) = mpsc::unbounded::<Request>();
    let accept = std::thread::Builder::new().name("debug-driver".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            let requests = requests.clone();
            std::thread::spawn(move || serve(stream, requests));
        }
    });
    if let Err(error) = accept {
        log::warn!("debug driver: {error}: the debug driver is off");
        return;
    }
    // Commands run on the UI thread, one at a time, in the order they came.
    cx.spawn(async move |cx| {
        while let Some((line, reply)) = incoming.next().await {
            let _ = reply.send(answer(&line, cx).await.to_string());
        }
    })
    .detach();
}

/// One connection: each line it sends gets one line back. It ends when the peer closes.
fn serve(stream: TcpStream, requests: mpsc::UnboundedSender<Request>) {
    let Ok(mut out) = stream.try_clone() else {
        return;
    };
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { return };
        if line.trim().is_empty() {
            continue;
        }
        let (reply, answer) = oneshot::channel();
        if requests.unbounded_send((line, reply)).is_err() {
            return;
        }
        let Ok(text) = futures::executor::block_on(answer) else {
            return;
        };
        if writeln!(out, "{text}").is_err() {
            return;
        }
    }
}

fn failure(code: &str, message: impl std::fmt::Display) -> Value {
    json!({"ok": false, "error": {"code": code, "message": message.to_string()}})
}

fn parse(line: &str) -> Result<Command, Value> {
    let request: Value = serde_json::from_str(line).map_err(|error| failure("bad_request", error))?;
    let Some(cmd) = request.get("cmd").and_then(Value::as_str) else {
        return Err(failure("bad_request", "expected an object with a string \"cmd\""));
    };
    match cmd {
        "tree" => Ok(Command::Tree),
        "inspector" => Ok(Command::Inspector),
        "actions" => Ok(Command::Actions),
        "action" => {
            let Some(name) = request.get("name").and_then(Value::as_str) else {
                return Err(failure("bad_request", "\"action\" needs a string \"name\""));
            };
            let data = request.get("data").cloned();
            Ok(Command::Action {
                name: name.to_string(),
                data,
            })
        }
        "keys" => {
            let Some(keys) = request.get("keys").and_then(Value::as_str) else {
                return Err(failure("bad_request", "\"keys\" needs a string \"keys\""));
            };
            // `Keystroke::parse` takes only a `&'static str`. Each key name leaks a few bytes: fine in a debug-build
            // driver that a test runner sends a handful of keys to.
            let keys = keys
                .split_whitespace()
                .map(|key| {
                    let key: &'static str = Box::leak(key.to_string().into_boxed_str());
                    Keystroke::parse(key).map_err(|error| failure("bad_request", format!("{key:?}: {error}")))
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Command::Keys(keys))
        }
        "type" => match request.get("text").and_then(Value::as_str) {
            Some(text) => Ok(Command::Type(text.to_string())),
            None => Err(failure("bad_request", "\"type\" needs a string \"text\"")),
        },
        "click" => {
            let coordinate = |name| request.get(name).and_then(Value::as_f64);
            match (coordinate("x"), coordinate("y")) {
                #[allow(clippy::cast_possible_truncation)]
                (Some(x), Some(y)) => Ok(Command::Click {
                    x: x as f32,
                    y: y as f32,
                }),
                _ => Err(failure("bad_request", "\"click\" needs numbers \"x\" and \"y\"")),
            }
        }
        other => Err(failure("unknown_command", format!("no command {other:?}"))),
    }
}

async fn answer(line: &str, cx: &mut AsyncApp) -> Value {
    match parse(line) {
        Err(error) => error,
        Ok(Command::Actions) => cx.update(|cx| json!({"ok": true, "actions": cx.all_action_names()})),
        Ok(Command::Action { name, data }) => cx.update(|cx| dispatch(&name, data, cx)),
        Ok(Command::Keys(keys)) => cx.update(|cx| input(keys.into_iter().map(Input::Key).collect(), cx)),
        Ok(Command::Type(text)) => cx.update(|cx| input(text.chars().map(|c| Input::Key(typed(c))).collect(), cx)),
        Ok(Command::Click { x, y }) => cx.update(|cx| input(vec![Input::Click(x, y)], cx)),
        Ok(Command::Inspector) => cx.update(toggle_inspector),
        Ok(Command::Tree) => {
            // ponytail: polls for up to 2 s; the frame the tree turns on normally draws within one.
            for _ in 0..40 {
                match cx.update(read_tree) {
                    Ok(Some(tree)) => return json!({"ok": true, "tree": tree}),
                    Ok(None) => cx.background_executor().timer(Duration::from_millis(50)).await,
                    Err(error) => return error,
                }
            }
            failure("no_tree", "the window drew no accessibility tree within 2 s")
        }
    }
}

/// The focused window, else the first one: with no window manager (a virtual display) none is focused.
fn front_window(cx: &App) -> Option<AnyWindowHandle> {
    cx.active_window().or_else(|| cx.windows().into_iter().next())
}

/// The front window's last tree, after turning the tree on. `Ok(None)` until a frame has built one.
fn read_tree(cx: &mut App) -> Result<Option<Value>, Value> {
    let Some(window) = front_window(cx) else {
        return Err(failure("no_window", "the app has no window"));
    };
    let text = window
        .update(cx, |_, window, _| {
            window.force_a11y_active();
            window.debug_a11y_tree_json()
        })
        .map_err(|error| failure("no_window", error))?;
    text.map(|text| serde_json::from_str(&text).map_err(|error| failure("no_tree", error)))
        .transpose()
}

/// Opens or closes the inspector on the front window. The key's action (`inspector::ToggleInspector`) acts on the
/// active window only, and a virtual display has none.
fn toggle_inspector(cx: &mut App) -> Value {
    let Some(window) = front_window(cx) else {
        return failure("no_window", "the app has no window");
    };
    match window.update(cx, |_, window, cx| nexus_desktop_ui::inspector::toggle(window, cx)) {
        Ok(_) => json!({"ok": true}),
        Err(error) => failure("no_window", error),
    }
}

fn dispatch(name: &str, data: Option<Value>, cx: &mut App) -> Value {
    if !cx.all_action_names().contains(&name) {
        return failure(
            "unknown_action",
            format!("no action {name:?}; {{\"cmd\":\"actions\"}} lists them"),
        );
    }
    let action = match cx.build_action(name, data) {
        Ok(action) => action,
        Err(error) => return failure("bad_action", format!("{error:#}")),
    };
    let Some(window) = front_window(cx) else {
        return failure("no_window", "the app has no window");
    };
    let dispatched = window.update(cx, |_, window, cx| {
        let available = window.available_actions(cx).iter().any(|other| other.name() == name);
        window.dispatch_action(action, cx);
        available
    });
    match dispatched {
        Ok(available) => json!({"ok": true, "available": available}),
        Err(error) => failure("no_window", error),
    }
}

#[derive(Clone)]
enum Input {
    Key(Keystroke),
    Click(f32, f32),
}

/// The key press that types `c`: its character, with no modifier, so the focused field inserts it as is.
fn typed(c: char) -> Keystroke {
    let key = match c {
        ' ' => "space".to_string(),
        '\n' => "enter".to_string(),
        c => c.to_lowercase().to_string(),
    };
    Keystroke {
        modifiers: Modifiers::default(),
        key,
        key_char: Some(c.to_string()),
    }
}

/// Sends each input to the front window through its own event dispatch: the system's input devices never see it.
fn input(inputs: Vec<Input>, cx: &mut App) -> Value {
    let Some(window) = front_window(cx) else {
        return failure("no_window", "the app has no window");
    };
    let sent = window.update(cx, |_, window, cx| {
        for each in inputs {
            match each {
                Input::Key(keystroke) => {
                    window.dispatch_keystroke(keystroke, cx);
                }
                Input::Click(x, y) => {
                    let position = point(px(x), px(y));
                    let modifiers = Modifiers::default();
                    for event in [
                        PlatformInput::MouseMove(MouseMoveEvent {
                            position,
                            pressed_button: None,
                            modifiers,
                        }),
                        PlatformInput::MouseDown(MouseDownEvent {
                            button: MouseButton::Left,
                            position,
                            modifiers,
                            click_count: 1,
                            first_mouse: false,
                        }),
                        PlatformInput::MouseUp(MouseUpEvent {
                            button: MouseButton::Left,
                            position,
                            modifiers,
                            click_count: 1,
                        }),
                    ] {
                        window.dispatch_event(event, cx);
                    }
                }
            }
        }
    });
    match sent {
        Ok(()) => json!({"ok": true}),
        Err(error) => failure("no_window", error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{TestAppContext, VisualContext as _, actions};
    use std::cell::Cell;
    use std::rc::Rc;

    actions!(debug_driver_test, [Ping]);

    fn code(answer: &Value) -> &str {
        answer["error"]["code"].as_str().unwrap_or("")
    }

    #[test]
    fn parses_each_command() {
        assert_eq!(parse(r#"{"cmd":"tree"}"#), Ok(Command::Tree));
        assert_eq!(parse(r#"{"cmd":"actions"}"#), Ok(Command::Actions));
        assert_eq!(parse(r#"{"cmd":"inspector"}"#), Ok(Command::Inspector));
        assert_eq!(
            parse(r#"{"cmd":"action","name":"workspace::NewChat"}"#),
            Ok(Command::Action {
                name: "workspace::NewChat".into(),
                data: None
            })
        );
        assert_eq!(
            parse(r#"{"cmd":"action","name":"a::B","data":{"x":1}}"#),
            Ok(Command::Action {
                name: "a::B".into(),
                data: Some(json!({"x": 1}))
            })
        );
        assert_eq!(
            parse(r#"{"cmd":"keys","keys":"tab  ctrl-a"}"#),
            Ok(Command::Keys(vec![
                Keystroke::parse("tab").unwrap(),
                Keystroke::parse("ctrl-a").unwrap()
            ]))
        );
        assert_eq!(parse(r#"{"cmd":"type","text":"Hi"}"#), Ok(Command::Type("Hi".into())));
        assert_eq!(
            parse(r#"{"cmd":"click","x":12,"y":3.5}"#),
            Ok(Command::Click { x: 12.0, y: 3.5 })
        );
    }

    #[test]
    fn a_typed_character_carries_itself_as_the_text() {
        let upper = typed('T');
        assert_eq!((upper.key.as_str(), upper.key_char.as_deref()), ("t", Some("T")));
        let space = typed(' ');
        assert_eq!((space.key.as_str(), space.key_char.as_deref()), ("space", Some(" ")));
        assert_eq!(typed('#').key_char.as_deref(), Some("#"));
    }

    #[gpui_kit::test]
    fn keys_press_a_binding_in_the_window(cx: &mut TestAppContext) {
        let pings = Rc::new(Cell::new(0));
        let seen = pings.clone();
        cx.update(|cx| {
            cx.on_action(move |_: &Ping, _| seen.set(seen.get() + 1));
            cx.bind_keys([gpui_kit::KeyBinding::new("ctrl-p", Ping, None)]);
        });
        cx.add_empty_window();
        let keys = vec![Input::Key(Keystroke::parse("ctrl-p").unwrap()); 2];
        assert_eq!(cx.update(|cx| input(keys, cx)), json!({"ok": true}));
        assert_eq!(pings.get(), 2);
    }

    struct Target(Rc<Cell<usize>>);

    impl gpui_kit::Render for Target {
        fn render(&mut self, _: &mut gpui_kit::Window, _: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
            use gpui_kit::{InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _};
            let clicks = self.0.clone();
            gpui_kit::div().size_full().child(
                gpui_kit::div()
                    .id("target")
                    .absolute()
                    .left(px(10.))
                    .top(px(10.))
                    .size(px(20.))
                    .on_click(move |_, _, _| clicks.set(clicks.get() + 1)),
            )
        }
    }

    #[gpui_kit::test]
    fn a_click_lands_on_what_is_drawn_there(cx: &mut TestAppContext) {
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let (_, cx) = cx.add_window_view(|_, _| Target(seen));
        cx.run_until_parked();
        // The App, not the window: `input` leases the window itself, as the driver's command loop does.
        let app: &mut TestAppContext = cx;
        assert_eq!(
            app.update(|cx| input(vec![Input::Click(200., 200.)], cx)),
            json!({"ok": true})
        );
        assert_eq!(clicks.get(), 0, "a click outside the target misses it");
        app.update(|cx| input(vec![Input::Click(20., 20.)], cx));
        assert_eq!(clicks.get(), 1);
    }

    /// While the inspector picks, a click selects what is under it and presses nothing; closed again, clicks land.
    #[gpui_kit::test]
    fn the_inspector_takes_clicks_until_it_closes(cx: &mut TestAppContext) {
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let (_, cx) = cx.add_window_view(|_, _| Target(seen));
        cx.run_until_parked();
        let app: &mut TestAppContext = cx;
        assert_eq!(app.update(toggle_inspector), json!({"ok": true}));
        app.run_until_parked();
        app.update(|cx| input(vec![Input::Click(20., 20.)], cx));
        assert_eq!(clicks.get(), 0, "the inspector picked the target");
        app.update(toggle_inspector);
        app.run_until_parked();
        app.update(|cx| input(vec![Input::Click(20., 20.)], cx));
        assert_eq!(clicks.get(), 1);
    }

    #[test]
    fn a_bad_line_is_an_error_answer_not_a_panic() {
        for (line, expected) in [
            ("not json", "bad_request"),
            ("", "bad_request"),
            ("[]", "bad_request"),
            (r#"{"cmd":1}"#, "bad_request"),
            (r#"{"cmd":"action"}"#, "bad_request"),
            (r#"{"cmd":"action","name":7}"#, "bad_request"),
            (r#"{"cmd":"click"}"#, "bad_request"),
            (r#"{"cmd":"click","x":"1","y":2}"#, "bad_request"),
            (r#"{"cmd":"keys"}"#, "bad_request"),
            (r#"{"cmd":"type","text":3}"#, "bad_request"),
            (r#"{"cmd":"drag"}"#, "unknown_command"),
        ] {
            let error = parse(line).unwrap_err();
            assert_eq!(error["ok"], json!(false), "{line}");
            assert_eq!(code(&error), expected, "{line}");
        }
    }

    #[gpui_kit::test]
    fn dispatches_a_registered_action_by_name(cx: &mut TestAppContext) {
        let pings = Rc::new(Cell::new(0));
        let seen = pings.clone();
        cx.update(|cx| {
            cx.on_action(move |_: &Ping, _| seen.set(seen.get() + 1));
        });
        cx.add_empty_window();
        let answer = cx.update(|cx| dispatch("debug_driver_test::Ping", None, cx));
        assert_eq!(answer, json!({"ok": true, "available": true}));
        assert_eq!(pings.get(), 1);
    }

    #[gpui_kit::test]
    fn an_unknown_action_is_an_error(cx: &mut TestAppContext) {
        cx.add_empty_window();
        let answer = cx.update(|cx| dispatch("nope::Nothing", None, cx));
        assert_eq!(code(&answer), "unknown_action");
    }

    #[gpui_kit::test]
    fn no_window_is_an_error(cx: &mut TestAppContext) {
        let answer = cx.update(|cx| dispatch("debug_driver_test::Ping", None, cx));
        assert_eq!(code(&answer), "no_window");
        assert_eq!(code(&cx.update(read_tree).unwrap_err()), "no_window");
    }

    #[gpui_kit::test]
    fn the_tree_turns_on_and_comes_back_after_a_frame(cx: &mut TestAppContext) {
        let window = cx.add_empty_window().window_handle();
        // The first read turns the tree on; no frame has built one yet.
        assert_eq!(cx.update(read_tree), Ok(None));
        window.update(cx, |_, window, _| window.refresh()).unwrap();
        cx.run_until_parked();
        let tree = cx.update(read_tree).unwrap().expect("a tree after a frame");
        assert!(
            tree["nodes"].as_object().is_some_and(|nodes| !nodes.is_empty()),
            "{tree}"
        );
    }
}
