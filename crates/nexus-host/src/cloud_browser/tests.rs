//! The machine's browser against a fake DevTools endpoint on loopback: no browser starts and nothing leaves the test.

use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;
use futures::{SinkExt, StreamExt};
use nexus_workbench::browser_routing::machine::{EVENT, Tabs};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use super::launch::{Launch, Launched, active_port, program};
use super::*;

/// The calls the fake browser took: method and, for `Runtime.evaluate`, the page call it made.
type Calls = Arc<Mutex<Vec<String>>>;

/// A fake browser: answers the DevTools calls the host makes, and says when pages open and load.
async fn fake_browser(calls: Calls) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("address").port();
    nexus_task::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let calls = calls.clone();
            nexus_task::spawn(async move {
                let Ok(socket) = tokio_tungstenite::accept_async(stream).await else {
                    return;
                };
                let (mut sink, mut source) = socket.split();
                let mut next_target = 0;
                while let Some(Ok(message)) = source.next().await {
                    let Ok(call) = serde_json::from_str::<Value>(message.to_text().unwrap_or_default()) else {
                        continue;
                    };
                    let (replies, label) = reply(&call, &mut next_target);
                    calls.lock().expect("calls").push(label);
                    for reply in replies {
                        if sink.send(Message::text(reply.to_string())).await.is_err() {
                            return;
                        }
                    }
                }
            });
        }
    });
    port
}

/// The page call inside a page script's expression, such as `read()` or `describe("#q")`.
fn page_call(expression: &str) -> Option<String> {
    let start = expression.find("value: (window.__nxPreview")? + "value: (window.__nxPreview".len();
    let rest = &expression[start..];
    let rest = rest.strip_prefix("?.").or_else(|| rest.strip_prefix('.'))?;
    let end = rest.find(") }; }")?;
    Some(rest[..end].to_string())
}

fn script_value(value: Value) -> Value {
    json!({"result": {"type": "string", "value": json!({"value": value}).to_string()}})
}

/// The fake's events and answer for one call, and the label the test reads.
fn reply(call: &Value, next_target: &mut u32) -> (Vec<Value>, String) {
    let id = &call["id"];
    let method = call["method"].as_str().unwrap_or_default();
    let session = call["sessionId"].as_str().unwrap_or_default().to_string();
    let target = session.strip_prefix("S-").unwrap_or_default().to_string();
    let event = |method: &str, params: Value| json!({"method": method, "params": params, "sessionId": session});
    let page =
        |target: &str, url: &str, title: &str| json!({"targetId": target, "type": "page", "url": url, "title": title});
    let mut events = Vec::new();
    let mut label = method.to_string();
    let result = match method {
        "Target.setDiscoverTargets" => {
            events.push(
                json!({"method": "Target.targetCreated", "params": {"targetInfo": page("P0", "about:blank", "")}}),
            );
            json!({})
        }
        "Target.createTarget" => {
            *next_target += 1;
            let made = format!("P{next_target}");
            events.push(
                json!({"method": "Target.targetCreated", "params": {"targetInfo": page(&made, "about:blank", "")}}),
            );
            json!({"targetId": made})
        }
        "Target.attachToTarget" => {
            json!({"sessionId": format!("S-{}", call["params"]["targetId"].as_str().unwrap_or_default())})
        }
        "Page.navigate" => {
            let url = call["params"]["url"].as_str().unwrap_or_default();
            label = format!("navigate {url}");
            events.push(event("Page.frameStartedLoading", json!({"frameId": target})));
            events.push(
                json!({"method": "Target.targetInfoChanged", "params": {"targetInfo": page(&target, url, "Shop")}}),
            );
            events.push(event("Page.frameStoppedLoading", json!({"frameId": target})));
            json!({"frameId": target, "loaderId": "L1"})
        }
        "Page.captureScreenshot" => {
            label = format!("capture {}", call["params"]["format"].as_str().unwrap_or_default());
            json!({"data": "iVBORw=="})
        }
        "Runtime.evaluate" => {
            let expression = call["params"]["expression"].as_str().unwrap_or_default();
            if expression == "document.readyState" {
                json!({"result": {"type": "string", "value": "complete"}})
            } else {
                let called = page_call(expression).unwrap_or_default();
                label = format!("page {called}");
                let value = if called.starts_with("read()") {
                    json!({"title": "Shop", "text": "Mugs", "elements": []})
                } else if called.starts_with("describe(") {
                    if called.contains("password") {
                        json!({"type": "password"})
                    } else {
                        json!({"type": "text", "name": "q"})
                    }
                } else if called.starts_with("purchase(") {
                    let text = if called.contains("buy") { "Buy now" } else { "Search" };
                    json!({"text": text, "label": "", "title": "", "submits": false, "near": "", "totals": "",
                           "page": {"url": "https://shop.example.com/", "title": "Shop", "card": false}})
                } else if called.starts_with("info()") {
                    json!({"logs": ["ready"]})
                } else {
                    json!("Done")
                };
                script_value(value)
            }
        }
        _ => json!({}),
    };
    let mut replies = events;
    replies.push(json!({"id": id, "result": result}));
    (replies, label)
}

/// Starts no browser: hands out the fake's address.
struct Fake(u16);

impl Launch for Fake {
    fn launch(&self, _profile: PathBuf) -> BoxFuture<'static, Result<Launched, String>> {
        let url = format!("ws://127.0.0.1:{}/devtools/browser/fake", self.0);
        Box::pin(async move { Ok(Launched { url, process: None }) })
    }
}

async fn browsers() -> (Arc<Browsers>, Calls, Hub, PathBuf) {
    let calls = Calls::default();
    let port = fake_browser(calls.clone()).await;
    let hub = Hub::new();
    let dir = std::env::temp_dir().join(format!("nh-browser-{}-{}", std::process::id(), port));
    (
        Browsers::with_launcher(hub.clone(), dir.clone(), Arc::new(Fake(port))),
        calls,
        hub,
        dir,
    )
}

async fn tool(browsers: &Browsers, thread: &str, name: &str, arguments: Value) -> Value {
    let message = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                         "params": {"name": name, "arguments": arguments}});
    browsers.answer_async(thread, &message).await["result"].clone()
}

fn text(result: &Value) -> Value {
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap_or_default()).unwrap_or(Value::Null)
}

#[tokio::test]
async fn the_agents_calls_drive_the_machines_browser_and_the_app_hears_its_tabs() {
    let before = first_seq();
    let (browsers, calls, hub, dir) = browsers().await;
    let mut pushes = hub.subscribe();
    let listed = browsers
        .answer_async("t1", &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
        .await;
    assert_eq!(
        listed["result"]["tools"].as_array().map(Vec::len),
        Some(12),
        "the app's tools"
    );

    let opened = tool(
        &browsers,
        "t1",
        "browser_open",
        json!({"url": "https://shop.example.com/"}),
    )
    .await;
    assert_eq!(opened["isError"], false, "{opened}");
    assert_eq!(text(&opened)["tab"], "t1", "the browser's first tab");
    let push: Value = serde_json::from_str(&pushes.recv().await.expect("a push")).expect("json");
    assert_eq!(push["event"], EVENT);
    let tabs: Tabs = serde_json::from_value(push["payload"].clone()).expect("tabs");
    assert_eq!((tabs.thread.as_str(), tabs.active.as_deref()), ("t1", Some("t1")));
    assert_eq!(tabs.tabs[0].url, "https://shop.example.com/");
    assert_eq!(tabs.tabs[0].title, "Shop");
    assert!(
        before > 0 && tabs.seq > before,
        "a restarted host numbers above the last one"
    );

    let read = text(&tool(&browsers, "t1", "browser_read", json!({})).await);
    assert_eq!(
        (read["title"].as_str(), read["url"].as_str()),
        (Some("Shop"), Some("https://shop.example.com/"))
    );
    let shot = tool(&browsers, "t1", "browser_screenshot", json!({})).await;
    assert_eq!(shot["content"][0]["type"], "image");
    assert_eq!(shot["content"][1]["text"], json!({"tab": "t1"}).to_string());
    let console = text(&tool(&browsers, "t1", "browser_console", json!({})).await);
    assert_eq!(console, json!({"tab": "t1", "logs": ["ready"]}));
    let typed = tool(
        &browsers,
        "t1",
        "browser_type",
        json!({"selector": "#q", "text": "mug"}),
    )
    .await;
    assert_eq!(typed["isError"], false, "{typed}");
    let new = text(
        &tool(
            &browsers,
            "t1",
            "browser_new_tab",
            json!({"url": "https://docs.example.com/"}),
        )
        .await,
    );
    assert_eq!(new["tab"], "t2");
    let listed = text(&tool(&browsers, "t1", "browser_tabs", json!({})).await);
    assert_eq!(listed["active"], "t2");
    assert_eq!(listed["tabs"].as_array().map(Vec::len), Some(2));

    // A page that the agent already shows keeps its state: no second navigation.
    tool(
        &browsers,
        "t1",
        "browser_open",
        json!({"url": "https://docs.example.com/", "tab": "t2"}),
    )
    .await;
    let navigations = calls
        .lock()
        .expect("calls")
        .iter()
        .filter(|call| call.starts_with("navigate"))
        .count();
    assert_eq!(navigations, 2);

    // The app's frame: a JPEG of the active tab.
    let frame = browsers.frame(json!({"thread": "t1"})).await.expect("a frame");
    assert_eq!(
        (frame["tab"].as_str(), frame["mediaType"].as_str()),
        (Some("t2"), Some("image/jpeg"))
    );
    assert!(calls.lock().expect("calls").iter().any(|call| call == "capture jpeg"));
    assert!(
        browsers.frame(json!({"thread": "t9"})).await.is_err(),
        "no browser for that session"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_full_browser_closes_its_oldest_tab_for_a_new_one() {
    let (browsers, calls, _hub, dir) = browsers().await;
    let url = json!({"url": "https://docs.example.com/"});
    tool(&browsers, "t1", "browser_open", url.clone()).await;
    for _ in 1..super::machine::MAX_TABS {
        let new = tool(&browsers, "t1", "browser_new_tab", url.clone()).await;
        assert_eq!(new["isError"], false, "{new}");
    }
    assert!(
        !calls
            .lock()
            .expect("calls")
            .iter()
            .any(|call| call == "Target.closeTarget")
    );
    let new = tool(&browsers, "t1", "browser_new_tab", url.clone()).await;
    assert_eq!(new["isError"], false, "a full browser still opens a tab: {new}");
    let listed = text(&tool(&browsers, "t1", "browser_tabs", json!({})).await);
    let ids: Vec<&str> = listed["tabs"]
        .as_array()
        .expect("tabs")
        .iter()
        .filter_map(|tab| tab["tab"].as_str())
        .collect();
    assert_eq!(ids.len(), super::machine::MAX_TABS);
    assert!(!ids.contains(&"t1"), "the oldest tab closed");
    assert_eq!(listed["active"], text(&new)["tab"], "the new tab is active");
    assert!(
        calls
            .lock()
            .expect("calls")
            .iter()
            .any(|call| call == "Target.closeTarget")
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_secret_field_or_a_purchase_is_refused_on_the_machine() {
    let (browsers, calls, _hub, dir) = browsers().await;
    tool(
        &browsers,
        "t1",
        "browser_open",
        json!({"url": "https://shop.example.com/"}),
    )
    .await;
    let secret = tool(
        &browsers,
        "t1",
        "browser_type",
        json!({"selector": "#password", "text": "fake"}),
    )
    .await;
    assert_eq!(secret["isError"], true);
    let said = text(&secret)["error"].as_str().unwrap_or_default().to_string();
    assert!(said.contains("a password") && said.contains("cloud machine"), "{said}");
    let bought = tool(&browsers, "t1", "browser_click", json!({"selector": "#buy"})).await;
    assert_eq!(bought["isError"], true);
    let said = text(&bought)["error"].as_str().unwrap_or_default().to_string();
    assert!(
        said.contains("purchase on shop.example.com") && said.contains("Nothing was bought"),
        "{said}"
    );
    // Neither reached the page; an ordinary click does.
    let clicked = tool(&browsers, "t1", "browser_click", json!({"selector": "#search"})).await;
    assert_eq!(clicked["isError"], false, "{clicked}");
    let calls = calls.lock().expect("calls").clone();
    assert!(!calls.iter().any(|call| call.starts_with("page type(")), "{calls:?}");
    assert_eq!(
        calls.iter().filter(|call| call.starts_with("page click(")).count(),
        1,
        "{calls:?}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn calls_without_a_tab_and_addresses_the_app_refuses_are_refused() {
    let (browsers, _calls, _hub, dir) = browsers().await;
    for (name, arguments) in [
        ("browser_open", json!({"url": "file:///etc/passwd"})),
        (
            "browser_open",
            json!({"url": format!("https://{}@example.com/", ["fake", "fake"].join(":"))}),
        ),
        ("browser_read", json!({"tab": "t7"})),
    ] {
        let refused = tool(&browsers, "t1", name, arguments.clone()).await;
        assert_eq!(refused["isError"], true, "{name} {arguments}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn at_most_three_browsers_run_and_the_one_idle_longest_closes() {
    let (browsers, _calls, hub, dir) = browsers().await;
    for thread in ["a", "b", "c"] {
        tool(&browsers, thread, "browser_tabs", json!({})).await;
    }
    let mut pushes = hub.subscribe();
    tool(&browsers, "d", "browser_tabs", json!({})).await;
    let closed: Value = serde_json::from_str(&pushes.recv().await.expect("a push")).expect("json");
    assert_eq!(closed["payload"]["thread"], "a", "the oldest closed first");
    assert_eq!(closed["payload"]["tabs"], json!([]));
    let running = lock(&browsers.slots)
        .values()
        .filter(|slot| lock(&slot.machine).is_some())
        .count();
    assert_eq!(running, MAX_BROWSERS);
    // Idle ones close; the next call starts its browser again.
    browsers.close_idle(Duration::ZERO).await;
    assert!(lock(&browsers.slots).values().all(|slot| lock(&slot.machine).is_none()));
    let listed = text(&tool(&browsers, "a", "browser_tabs", json!({})).await);
    assert_eq!(listed["tabs"].as_array().map(Vec::len), Some(1));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_fourth_browser_waits_for_a_busy_one_to_become_idle() {
    let (browsers, _calls, _hub, dir) = browsers().await;
    let mut acting = Vec::new();
    for thread in ["a", "b", "c"] {
        tool(&browsers, thread, "browser_tabs", json!({})).await;
        acting.push(browsers.slot(thread));
    }
    let mut held = Vec::new();
    for slot in &acting {
        held.push(slot.acting.lock().await);
    }
    // Every browser acts: a call of another session is refused only after the wait.
    tokio::time::pause();
    let refused = tool(&browsers, "d", "browser_tabs", json!({})).await;
    tokio::time::resume();
    assert_eq!(refused["isError"], true, "{refused}");
    // One action ends while two other sessions wait: each gets a browser in turn, and no more than the most run.
    let end = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        held.clear();
    };
    let (d, e, ()) = tokio::join!(
        tool(&browsers, "d", "browser_tabs", json!({})),
        tool(&browsers, "e", "browser_tabs", json!({})),
        end
    );
    for result in [&d, &e] {
        assert_eq!(result["isError"], false, "{result}");
    }
    let running = lock(&browsers.slots)
        .values()
        .filter(|slot| lock(&slot.machine).is_some())
        .count();
    assert_eq!(running, MAX_BROWSERS);
    let _ = std::fs::remove_dir_all(dir);
}

/// On a cloud machine the relay answers a browser call on the machine: the app hears no call, only the tabs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cloud_relay_runs_browser_calls_on_the_machine_not_in_the_app() {
    use nexus_workbench::app_socket::{self, CALL_EVENT};
    let (browsers, _calls, hub, dir) = browsers().await;
    let mut pushes = hub.subscribe();
    let relay = crate::app_relay::AppRelay::bind(hub, Arc::new(|| ("gw|acme".into(), "me".into()))).expect("bind");
    relay.browse_here(browsers);
    let token = relay.grant("t1", "gw|acme", "ns_1", "me");
    let address = relay.address();
    let reply = nexus_task::spawn_blocking(move || {
        let request = json!({"token": token, "message": {"jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": {"name": "browser_open", "arguments": {"url": "https://shop.example.com/"}}}});
        app_socket::relay(&address, &request, Duration::from_secs(20)).expect("a reply")
    })
    .await
    .expect("the caller");
    let reply: Value = serde_json::from_str(reply.trim()).expect("json");
    assert_eq!(reply["id"], 4);
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    let push: Value = serde_json::from_str(&pushes.recv().await.expect("a push")).expect("json");
    assert_eq!(push["event"], EVENT, "the tabs, not a call for the app");
    assert_ne!(push["event"], CALL_EVENT);
    assert_eq!(push["payload"]["thread"], "t1");
    // Other tools still go to the app: with none connected, they say so at once.
    drop(pushes);
    let token = relay.grant("t1", "gw|acme", "ns_1", "me");
    let reply = nexus_task::spawn_blocking(move || {
        let request = json!({"token": token, "tools": nexus_workbench::mcp_servers::PULL_REQUEST_TOOLS,
            "message": {"jsonrpc": "2.0", "id": 5}});
        app_socket::relay(&address, &request, Duration::from_secs(20)).expect("a reply")
    })
    .await
    .expect("the caller");
    assert!(reply.contains("no Nexus app is connected"), "{reply}");
    relay.close();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_browser_is_found_in_the_image_and_its_port_read() {
    let home = std::env::temp_dir().join(format!("nh-browser-home-{}", std::process::id()));
    let build = home.join(".nexus/browsers/chromium-1234/chrome-linux64");
    std::fs::create_dir_all(&build).expect("dirs");
    std::fs::write(build.join("chrome"), "").expect("file");
    assert_eq!(program(None, "".into(), &home), Some(build.join("chrome")));
    // Chrome on the path wins over Playwright's.
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    std::fs::write(bin.join("google-chrome"), "").expect("file");
    assert_eq!(
        program(None, bin.clone().into_os_string(), &home),
        Some(bin.join("google-chrome"))
    );
    // The variable wins over both, when it names a file.
    assert_eq!(
        program(Some(build.join("chrome")), bin.clone().into_os_string(), &home),
        Some(build.join("chrome"))
    );
    assert_eq!(program(None, "".into(), &home.join("none")), None);
    let _ = std::fs::remove_dir_all(&home);

    assert_eq!(
        active_port("9222\n/devtools/browser/abc\n").as_deref(),
        Some("ws://127.0.0.1:9222/devtools/browser/abc")
    );
    for text in ["", "0\n/devtools/browser/x", "9222\n/json", "port\n/devtools/browser/x"] {
        assert_eq!(active_port(text), None, "{text:?}");
    }
    assert!(super::devtools::loopback("ws://127.0.0.1:9222/devtools/browser/x").is_ok());
    for url in [
        "ws://example.com:9222/x",
        "wss://127.0.0.1:9222/x",
        "ws://10.0.0.2:9222/x",
    ] {
        assert!(super::devtools::loopback(url).is_err(), "{url}");
    }
    let flags = super::launch::arguments(std::path::Path::new("/tmp/p"));
    assert!(flags.contains(&"--headless=new".to_string()));
    assert!(flags.contains(&"--remote-debugging-address=127.0.0.1".to_string()));
    assert!(
        !flags.iter().any(|flag| flag.contains("no-sandbox")),
        "the sandbox stays on"
    );
}

#[test]
fn popups_join_the_tabs_and_closed_pages_leave() {
    let page = |target: &str, url: &str| {
        json!({"method": "Target.targetCreated",
        "params": {"targetInfo": {"targetId": target, "type": "page", "url": url, "title": ""}}})
    };
    let tabs = super::machine::follow_for_tests(&[
        page("P0", "about:blank"),
        page("P1", "https://a.example/"),
        json!({"method": "Target.targetCreated", "params": {"targetInfo": {"targetId": "W", "type": "service_worker"}}}),
        json!({"method": "Page.frameStartedLoading", "params": {"frameId": "P1"}}),
        json!({"method": "Target.targetDestroyed", "params": {"targetId": "P0"}}),
    ]);
    assert_eq!(
        tabs,
        vec![("t2".to_string(), "https://a.example/".to_string(), String::new(), true)]
    );
}

#[tokio::test]
async fn parallel_calls_on_one_session_wait_their_turn_instead_of_failing() {
    let (browsers, _calls, _hub, dir) = browsers().await;
    // The first call holds the session while it starts the browser; the others arrive meanwhile.
    let (opened, tabs, read) = tokio::join!(
        tool(
            &browsers,
            "t1",
            "browser_open",
            json!({"url": "https://shop.example.com/"})
        ),
        tool(&browsers, "t1", "browser_tabs", json!({})),
        tool(&browsers, "t1", "browser_read", json!({})),
    );
    for result in [&opened, &tabs, &read] {
        assert_eq!(result["isError"], false, "{result}");
    }
    let _ = std::fs::remove_dir_all(dir);
}
