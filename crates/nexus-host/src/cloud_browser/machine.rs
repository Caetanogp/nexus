//! One session's browser on the machine: its tabs, and the agent's tool actions on them, as the app's session browser
//! runs them (`nexus-desktop-side`'s `browser/agent.rs`). Each action is the app's: the page script for read, click,
//! type and console, and `Page.captureScreenshot` for a screenshot. The page script is installed on every new document,
//! so the console is kept from the page's start.
//!
//! The app's safety rules hold, with nobody to hand the browser to: `browser_type` on a password, card or ID field is
//! refused, and so is a click that would complete a purchase.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use nexus_workbench::browser_routing::machine::{Tab as PushedTab, Tabs};
use nexus_workbench::browser_routing::server::{self, moves, route};
use nexus_workbench::browser_routing::{fields, purchase};
use serde_json::{Value, json};

use super::devtools::Devtools;
use super::launch::{HEIGHT, Launched, WIDTH};

/// The page script: `nexus_browser::PAGE_SCRIPT`'s file. `nexus-browser` reads the person's cookies, which this host
/// never builds, so the file is read from there.
pub(crate) const PAGE_SCRIPT: &str = include_str!("../../../nexus-browser/src/page.js");
/// The session browser's tab limit (`nexus_browser::MAX_TABS`).
pub(crate) const MAX_TABS: usize = 20;
/// How long a page has to finish loading, and to answer a script: the app's.
const LOAD_WAIT: Duration = Duration::from_secs(8);
const SCRIPT_WAIT: Duration = Duration::from_secs(4);
/// The largest screenshot, as the app's (`preview::CAPTURE_BYTES`).
const CAPTURE_BYTES: usize = 10 * 1024 * 1024;
/// The largest frame the app gets, in base64: well under Gateway's per-event cap.
pub(crate) const FRAME_BYTES: usize = 192 * 1024;

#[derive(Debug, Clone)]
struct TabState {
    id: String,
    target: String,
    session: Option<String>,
    url: String,
    title: String,
    loading: bool,
}

#[derive(Debug, Default)]
struct State {
    tabs: Vec<TabState>,
    active: Option<String>,
    next: u64,
}

impl State {
    fn find(&self, id: &str) -> Option<&TabState> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    fn by_target(&mut self, target: &str) -> Option<&mut TabState> {
        self.tabs.iter_mut().find(|tab| tab.target == target)
    }

    /// The tab a full browser closes for a new one: the oldest tab other than the active one. None while a tab is free.
    fn oldest_inactive(&self) -> Option<TabState> {
        if self.tabs.len() < MAX_TABS {
            return None;
        }
        self.tabs
            .iter()
            .find(|tab| self.active.as_deref() != Some(tab.id.as_str()))
            .cloned()
    }

    /// The tab of page `target`, added when it is new and the browser holds fewer than [`MAX_TABS`].
    fn add(&mut self, target: &str, url: &str, title: &str) -> Option<String> {
        if let Some(tab) = self.by_target(target) {
            return Some(tab.id.clone());
        }
        if self.tabs.len() >= MAX_TABS {
            return None;
        }
        self.next += 1;
        let id = format!("t{}", self.next);
        self.tabs.push(TabState {
            id: id.clone(),
            target: target.into(),
            session: None,
            url: url.into(),
            title: title.into(),
            loading: false,
        });
        Some(id)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A session's browser: its DevTools connection, its tabs, and its process and profile, which go with it.
pub(crate) struct Machine {
    devtools: Devtools,
    state: Arc<Mutex<State>>,
    process: Mutex<Option<tokio::process::Child>>,
    watcher: tokio::task::JoinHandle<()>,
    _profile: Option<tempfile::TempDir>,
}

impl Machine {
    /// Connects to a started browser and follows its pages. `profile` goes when the browser does.
    pub(crate) async fn start(launched: Launched, profile: Option<tempfile::TempDir>) -> Result<Machine, String> {
        let devtools = Devtools::connect(&launched.url).await?;
        let state = Arc::new(Mutex::new(State::default()));
        let mut events = devtools.events();
        let followed = state.clone();
        let watcher = nexus_task::spawn(async move {
            loop {
                match events.recv().await {
                    Ok(event) => follow(&mut lock(&followed), &event),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => break,
                }
            }
        });
        devtools
            .call(None, "Target.setDiscoverTargets", json!({"discover": true}))
            .await?;
        Ok(Machine {
            devtools,
            state,
            process: Mutex::new(launched.process),
            watcher,
            _profile: profile,
        })
    }

    /// Whether the browser still answers.
    pub(crate) fn open(&self) -> bool {
        self.devtools.open()
    }

    /// Closes the browser: it is asked first, then its process ends.
    pub(crate) async fn close(&self) {
        let _ = tokio::time::timeout(
            Duration::from_secs(2),
            self.devtools.call(None, "Browser.close", json!({})),
        )
        .await;
        let process = lock(&self.process).take();
        if let Some(mut process) = process
            && tokio::time::timeout(Duration::from_secs(3), process.wait())
                .await
                .is_err()
        {
            let _ = process.kill().await;
        }
    }

    /// The tabs, for `browser_tabs`, in the app's shape.
    pub(crate) fn tabs_value(&self) -> Value {
        let state = lock(&self.state);
        json!({
            "active": state.active,
            "tabs": state.tabs.iter().map(|tab| json!({
                "tab": tab.id,
                "url": tab.url,
                "title": tab.title,
                "active": state.active.as_deref() == Some(tab.id.as_str()),
                "loading": tab.loading,
                "agentAllowed": true,
            })).collect::<Vec<_>>(),
        })
    }

    /// The tabs as the host pushes them to the app.
    pub(crate) fn snapshot(&self, thread: &str, seq: u64) -> Tabs {
        let state = lock(&self.state);
        Tabs {
            thread: thread.into(),
            seq,
            active: state.active.clone(),
            tabs: state
                .tabs
                .iter()
                .map(|tab| PushedTab {
                    tab: tab.id.clone(),
                    url: tab.url.clone(),
                    title: tab.title.clone(),
                    loading: tab.loading,
                })
                .collect(),
        }
    }

    /// Runs the agent's tool `name` with `args`.
    pub(crate) async fn perform(&self, name: &str, args: &Value) -> Result<Value, String> {
        match name {
            "browser_tabs" => return Ok(self.tabs_value()),
            "browser_new_tab" => {
                let url = web_url(args["url"].as_str().ok_or("An address is required.")?)?;
                let tab = self.new_tab().await?;
                self.navigate(&tab, &url).await?;
                lock(&self.state).active = Some(tab.clone());
                return Ok(json!({"tab": tab, "url": url}));
            }
            _ => {}
        }
        let (action, named) = route(name, args)?;
        let tab = match named {
            Some(id) => {
                if lock(&self.state).find(&id).is_none() {
                    return Err(format!("No browser tab {id}. List the tabs with browser_tabs."));
                }
                id
            }
            None => match self.default_tab() {
                Some(tab) => tab,
                None if action == "navigate" => self.new_tab().await?,
                None => return Err("Use browser_open with the website's address first.".into()),
            },
        };
        if !moves(action) {
            self.wait_loaded(&tab).await?;
        }
        let result = self.run(action, &tab, args).await;
        if result.is_ok() && !matches!(name, "browser_read" | "browser_console" | "browser_screenshot") {
            lock(&self.state).active = Some(tab.clone());
        }
        if name == "browser_console" {
            return result.map(|value| json!({"tab": tab, "logs": value["logs"]}));
        }
        result.map(|mut value| {
            if let Some(object) = value.as_object_mut() {
                object.insert("tab".into(), json!(tab));
                value
            } else {
                json!({"tab": tab, "result": value})
            }
        })
    }

    /// A JPEG of tab `tab`'s viewport (else the active tab's) for the app, under [`FRAME_BYTES`].
    pub(crate) async fn frame(&self, tab: Option<&str>) -> Result<(String, String), String> {
        let tab = match tab {
            Some(tab) if lock(&self.state).find(tab).is_some() => tab.to_string(),
            Some(tab) => return Err(format!("No browser tab {tab}.")),
            None => self.default_tab().ok_or("The machine's browser has no tab.")?,
        };
        let session = self.session_of(&tab).await?;
        let tries = [
            json!({"format": "jpeg", "quality": 60}),
            json!({"format": "jpeg", "quality": 40,
                   "clip": {"x": 0, "y": 0, "width": WIDTH, "height": HEIGHT, "scale": 0.5}}),
        ];
        for params in tries {
            let shot = self
                .devtools
                .call(Some(&session), "Page.captureScreenshot", params)
                .await?;
            let data = shot["data"].as_str().ok_or("The tab could not be captured.")?;
            if data.len() <= FRAME_BYTES {
                return Ok((tab, data.to_string()));
            }
        }
        Err("The tab's frame is too large.".into())
    }

    /// The tab a call without one drives: the active tab, else the first.
    fn default_tab(&self) -> Option<String> {
        let state = lock(&self.state);
        state
            .active
            .clone()
            .filter(|id| state.find(id).is_some())
            .or_else(|| state.tabs.first().map(|tab| tab.id.clone()))
    }

    /// A new blank tab. A full browser first closes its oldest tab other than the active one: every tab on the
    /// machine's browser is the agent's, and one action runs at a time, so no other tab is in use.
    async fn new_tab(&self) -> Result<String, String> {
        let oldest = lock(&self.state).oldest_inactive();
        if let Some(oldest) = oldest {
            self.devtools
                .call(None, "Target.closeTarget", json!({"targetId": oldest.target}))
                .await?;
            let mut state = lock(&self.state);
            state.tabs.retain(|tab| tab.id != oldest.id);
        }
        let created = self
            .devtools
            .call(None, "Target.createTarget", json!({"url": "about:blank"}))
            .await?;
        let target = created["targetId"].as_str().ok_or("The browser opened no tab.")?;
        lock(&self.state)
            .add(target, "about:blank", "")
            .ok_or_else(|| "The browser holds no more tabs.".to_string())
    }

    /// The page session of tab `tab`, attached on first use, with the page script on every new document.
    async fn session_of(&self, tab: &str) -> Result<String, String> {
        let (target, session) = {
            let state = lock(&self.state);
            let found = state.find(tab).ok_or("The browser tab closed.")?;
            (found.target.clone(), found.session.clone())
        };
        if let Some(session) = session {
            return Ok(session);
        }
        let attached = self
            .devtools
            .call(
                None,
                "Target.attachToTarget",
                json!({"targetId": target, "flatten": true}),
            )
            .await?;
        let session = attached["sessionId"]
            .as_str()
            .ok_or("The browser tab could not be reached.")?
            .to_string();
        self.devtools.call(Some(&session), "Page.enable", json!({})).await?;
        self.devtools
            .call(
                Some(&session),
                "Page.addScriptToEvaluateOnNewDocument",
                json!({"source": PAGE_SCRIPT}),
            )
            .await?;
        if let Some(found) = lock(&self.state).by_target(&target) {
            found.session = Some(session.clone());
        }
        Ok(session)
    }

    fn set_loading(&self, tab: &str, loading: bool) {
        if let Some(found) = lock(&self.state).tabs.iter_mut().find(|found| found.id == tab) {
            found.loading = loading;
        }
    }

    async fn run(&self, action: &str, tab: &str, args: &Value) -> Result<Value, String> {
        match action {
            "navigate" => {
                let url = web_url(args["url"].as_str().ok_or("An address is required.")?)?;
                self.navigate(tab, &url).await?;
                Ok(Value::Null)
            }
            "back" | "forward" => {
                let session = self.session_of(tab).await?;
                let history = self
                    .devtools
                    .call(Some(&session), "Page.getNavigationHistory", json!({}))
                    .await?;
                let step: i64 = if action == "back" { -1 } else { 1 };
                let index = history["currentIndex"].as_i64().unwrap_or_default() + step;
                let Some(entry) = usize::try_from(index)
                    .ok()
                    .and_then(|index| history["entries"].get(index))
                    .and_then(|entry| entry["id"].as_i64())
                else {
                    return Ok(Value::Null);
                };
                self.set_loading(tab, true);
                self.devtools
                    .call(Some(&session), "Page.navigateToHistoryEntry", json!({"entryId": entry}))
                    .await?;
                self.wait_loaded(tab).await?;
                Ok(Value::Null)
            }
            "reload" => {
                let session = self.session_of(tab).await?;
                self.set_loading(tab, true);
                self.devtools.call(Some(&session), "Page.reload", json!({})).await?;
                self.wait_loaded(tab).await?;
                Ok(Value::Null)
            }
            "read" => {
                let mut read = self.evaluate(tab, "window.__nxPreview.read()").await?;
                if !read.is_object() {
                    return Err("The website returned an invalid page snapshot.".into());
                }
                read["url"] = json!(lock(&self.state).find(tab).map(|found| found.url.clone()));
                Ok(read)
            }
            "click" => {
                let selector = selector(args)?;
                let control = self
                    .evaluate(tab, &format!("window.__nxPreview.purchase({})", json!(selector)))
                    .await?;
                let url = lock(&self.state)
                    .find(tab)
                    .map(|found| found.url.clone())
                    .unwrap_or_default();
                if let Some(found) = purchase::detect(&control, &url) {
                    return Err(purchase_refusal(&found));
                }
                self.evaluate(tab, &format!("window.__nxPreview.click({})", json!(selector)))
                    .await
            }
            "type" => {
                let selector = selector(args)?;
                let text = args["text"]
                    .as_str()
                    .filter(|text| text.len() <= 16000)
                    .ok_or("Text is required.")?;
                let field = self
                    .evaluate(tab, &format!("window.__nxPreview.describe({})", json!(selector)))
                    .await?;
                if let Some(kind) = fields::classify(&field) {
                    return Err(secret_refusal(kind));
                }
                self.evaluate(
                    tab,
                    &format!("window.__nxPreview.type({},{})", json!(selector), json!(text)),
                )
                .await
            }
            "screenshot" => {
                let session = self.session_of(tab).await?;
                let shot = self
                    .devtools
                    .call(Some(&session), "Page.captureScreenshot", json!({"format": "png"}))
                    .await?;
                let data = shot["data"].as_str().ok_or("The preview could not be captured.")?;
                if data.len() / 4 * 3 > CAPTURE_BYTES {
                    return Err("The screenshot is too large.".into());
                }
                Ok(json!({"mediaType": "image/png", "data": data, "name": "preview.png"}))
            }
            "info" => {
                let info = self.evaluate(tab, "window.__nxPreview?.info() ?? {}").await?;
                Ok(if info.is_object() { info } else { json!({}) })
            }
            _ => Err("Unknown browser action.".into()),
        }
    }

    /// Opens `url` in tab `tab`. The address it shows already stays, with its page state, as in the app.
    async fn navigate(&self, tab: &str, url: &str) -> Result<(), String> {
        if lock(&self.state).find(tab).is_some_and(|found| found.url == url) {
            return Ok(());
        }
        let session = self.session_of(tab).await?;
        self.set_loading(tab, true);
        let opened = self
            .devtools
            .call(Some(&session), "Page.navigate", json!({"url": url}))
            .await;
        let opened = match opened {
            Ok(opened) => opened,
            Err(error) => {
                self.set_loading(tab, false);
                return Err(error);
            }
        };
        if let Some(error) = opened["errorText"].as_str().filter(|error| !error.is_empty()) {
            self.set_loading(tab, false);
            return Err(format!("The page did not open: {error}"));
        }
        if opened.get("loaderId").is_none() {
            // A move within the same document: nothing loads.
            self.set_loading(tab, false);
        }
        self.wait_loaded(tab).await
    }

    /// Waits for tab `tab` to finish loading: the browser says it stopped, and the document is no longer loading.
    async fn wait_loaded(&self, tab: &str) -> Result<(), String> {
        let deadline = Instant::now() + LOAD_WAIT;
        tokio::time::sleep(Duration::from_millis(50)).await;
        loop {
            let loading = lock(&self.state)
                .find(tab)
                .map(|found| found.loading)
                .ok_or("The browser tab closed.")?;
            if !loading {
                break;
            }
            if Instant::now() >= deadline {
                return Err(STILL_LOADING.into());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let session = self.session_of(tab).await?;
        loop {
            let state = self
                .devtools
                .call(
                    Some(&session),
                    "Runtime.evaluate",
                    json!({"expression": "document.readyState", "returnByValue": true}),
                )
                .await?;
            if state["result"]["value"] != "loading" {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(STILL_LOADING.into());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Evaluates `expression` with the page script on tab `tab`'s page, as the app does.
    async fn evaluate(&self, tab: &str, expression: &str) -> Result<Value, String> {
        let session = self.session_of(tab).await?;
        let call = self.devtools.call(
            Some(&session),
            "Runtime.evaluate",
            json!({"expression": server::script(PAGE_SCRIPT, expression), "returnByValue": true}),
        );
        let result = tokio::time::timeout(SCRIPT_WAIT, call)
            .await
            .map_err(|_| "The preview did not answer.".to_string())??;
        server::script_answer(&result)
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        self.watcher.abort();
    }
}

const STILL_LOADING: &str = "The website is still loading. Try reading it again shortly.";

/// Follows one browser event: pages opened, changed and closed, and a page's main frame loading.
fn follow(state: &mut State, event: &Value) {
    let params = &event["params"];
    match event["method"].as_str().unwrap_or_default() {
        "Target.targetCreated" | "Target.targetInfoChanged" => {
            let info = &params["targetInfo"];
            if info["type"] != "page" {
                return;
            }
            let target = info["targetId"].as_str().unwrap_or_default();
            let (url, title) = (
                info["url"].as_str().unwrap_or_default(),
                info["title"].as_str().unwrap_or_default(),
            );
            if target.is_empty() {
                return;
            }
            match state.by_target(target) {
                Some(tab) => {
                    tab.url = url.into();
                    tab.title = title.into();
                }
                None => {
                    state.add(target, url, title);
                }
            }
        }
        "Target.targetDestroyed" => {
            let target = params["targetId"].as_str().unwrap_or_default();
            let gone: Vec<String> = state
                .tabs
                .iter()
                .filter(|tab| tab.target == target)
                .map(|tab| tab.id.clone())
                .collect();
            state.tabs.retain(|tab| tab.target != target);
            if state.active.as_ref().is_some_and(|active| gone.contains(active)) {
                state.active = None;
            }
        }
        "Target.detachedFromTarget" => {
            let session = params["sessionId"].as_str();
            for tab in &mut state.tabs {
                if tab.session.as_deref() == session {
                    tab.session = None;
                }
            }
        }
        method @ ("Page.frameStartedLoading" | "Page.frameStoppedLoading") => {
            // A page's main frame has its target's id.
            let frame = params["frameId"].as_str().unwrap_or_default();
            if let Some(tab) = state.by_target(frame) {
                tab.loading = method == "Page.frameStartedLoading";
            }
        }
        _ => {}
    }
}

/// An HTTP or HTTPS address with a host and no username or password, as the app's browser opens.
pub(crate) fn web_url(text: &str) -> Result<String, String> {
    let url = url::Url::parse(text).map_err(|_| "Enter an HTTP or HTTPS address.")?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Enter an HTTP or HTTPS address without a username or password.".into());
    }
    Ok(url.to_string())
}

fn selector(args: &Value) -> Result<&str, String> {
    args["selector"]
        .as_str()
        .filter(|value| value.len() <= 2000)
        .ok_or_else(|| "A selector is required.".to_string())
}

/// What the agent hears for a password, card or ID field: nobody can fill it on the machine's browser.
pub(crate) fn secret_refusal(kind: fields::Kind) -> String {
    format!(
        "This field asks for {}. No agent types a password, card number or ID. This browser runs on the cloud \
         machine, so the person cannot fill it here. Do not ask for the value in the chat. Tell the person what the \
         step needs, and go on without it.",
        kind.noun()
    )
}

/// What the agent hears for a click that would complete a purchase: nobody can approve it on the machine's browser.
pub(crate) fn purchase_refusal(found: &purchase::Purchase) -> String {
    let price = found
        .price
        .as_ref()
        .map(|price| format!(" for {price}"))
        .unwrap_or_default();
    format!(
        "This click would complete a purchase on {}{price}. A purchase needs the person's approval, and nobody can \
         approve it on the cloud machine's browser. Nothing was bought. Ask the person in the chat.",
        found.merchant
    )
}

#[cfg(test)]
pub(crate) fn follow_for_tests(events: &[Value]) -> Vec<(String, String, String, bool)> {
    let mut state = State::default();
    for event in events {
        follow(&mut state, event);
    }
    state
        .tabs
        .into_iter()
        .map(|tab| (tab.id, tab.url, tab.title, tab.loading))
        .collect()
}
