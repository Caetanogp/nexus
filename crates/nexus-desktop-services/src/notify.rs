//! System notifications for Code sessions: a session that needs the
//! person (an approval, a question) or finished a turn, and a pull request change (`pr_watch.rs`). The text and the
//! rules are `nexus_desktop_core::notify`'s; this module is GPUI's [`Notifier`].
//!
//! They show through GPUI's own platform layer (`App::show_system_notification`): the XDG notification service over
//! D-Bus on Linux (through `notify-rust`), the user notification center on macOS
//! and toasts on Windows. A click comes back as `on_system_notification_response` on every platform, and opens the
//! session ([`clicked`]).
//!
//! Its title says which session it is: a local session's name (else its title) and project, read from the store
//! ([`headline`]); a remote one's as `machines.rs` names it, with its computer.
//!
//! A notification is shown when the person's rules allow it (Settings › Notifications, `nexus_desktop_core::
//! notify_rules`: "Sessions", each moment's switch, servers, a pause, muted sessions), and the person is not looking at
//! that session: a focused window with the session on screen ([`viewing`]). Each window reports what it shows; only
//! the focused one counts.
//!
//! A finished turn, an error and a pull request change offer "Mute" ([`MUTE`]): the session's later moments stay quiet
//! but for the ones that need the person. A pull request change the agent was not sent offers "Send to the agent"
//! ([`SEND`]).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
pub use nexus_desktop_core::notify::{
    AgentNames, Moment, Notifier, body, context, message, moment_of, screen_key, title, wanted,
};
pub use nexus_desktop_core::notify_buttons::{ALLOW, Buttons, buttons};
use nexus_desktop_core::notify_rules;
use nexus_desktop_core::settings::Settings;
use nexus_workbench::event::ThreadSummary;
#[cfg(test)]
use nexus_workbench::event::WbEvent;

/// The button that mutes the session's later moments, but for the ones that need the person.
pub const MUTE: &str = "mute";
/// The button that sends a pull request change to the session's agent, as the pull request card's "Send to agent".
pub const SEND: &str = "send";

/// What one window shows now, as its workspace last drew it.
#[derive(Default)]
struct Seen {
    focused: bool,
    on_screen: Option<String>,
}

/// What the person looks at across the windows: the focused window's session, or nothing when no window has the focus.
fn looking(windows: &HashMap<u64, Seen>) -> (bool, Option<String>) {
    windows
        .values()
        .find(|seen| seen.focused)
        .map(|seen| (true, seen.on_screen.clone()))
        .unwrap_or((false, None))
}

/// A notification for the UI thread to show.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    /// `session:<n>`: a click hands it back, and [`clicked`] finds the session by it.
    pub tag: String,
    pub title: String,
    pub body: String,
    /// Its buttons, as (id, label): a response names the one pressed.
    pub actions: Vec<(&'static str, &'static str)>,
}

/// What a clicked notification opens: a session, or its pull request page for a pull request change.
#[derive(Debug, Clone, PartialEq)]
pub struct Opens {
    pub thread_id: String,
    pub pull: bool,
    /// The approval its "Allow once" button ([`ALLOW`]) answers; None without that button.
    pub allows: Option<String>,
    /// The session's name as the notification said it: what Settings lists when "Mute" ([`MUTE`]) mutes it.
    pub title: String,
}

struct State {
    /// By window (`WindowId::as_u64`).
    seen: Mutex<HashMap<u64, Seen>>,
    out: UnboundedSender<Shown>,
    /// What each shown notification opens, by tag: a server's session too (`machines.rs`), by its own id.
    opens: Mutex<HashMap<String, Opens>>,
    /// The Assistant's notifications: the conversation each opens its pane on, by tag.
    agent_opens: Mutex<HashMap<String, Option<String>>>,
    /// The organization's notifications (`path_notices.rs`): the app page each opens, by tag.
    nexus_opens: Mutex<HashMap<String, Option<String>>>,
    next: Mutex<u64>,
}

/// The app's one notifier state, set at launch ([`start`]). Tests make their own [`State`], so a test's notification
/// never reaches another test's queue: the socket tests' secret requests notify too.
static STATE: OnceLock<State> = OnceLock::new();

/// At launch: the notifications to show, for the UI thread.
pub fn start() -> UnboundedReceiver<Shown> {
    let (state, shown) = State::new();
    let _ = STATE.set(state);
    shown
}

/// The workspace of `window` drew `on_screen` (a Code session's id, or None), in a window that has the focus or not.
/// Returns the session the person now looks at, when that changed: the caller marks it seen (`pr_watch::seen`).
#[must_use]
pub fn viewing(window: u64, focused: bool, on_screen: Option<&str>) -> Option<String> {
    #[cfg(any(test, feature = "test-support"))]
    TOLD.with(|told| told.borrow_mut().push((window, on_screen.map(String::from))));
    STATE.get().and_then(|state| state.viewing(window, focused, on_screen))
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    /// What each [`viewing`] call told, in order: tests read it, as the app's [`STATE`] is never set in tests.
    pub static TOLD: std::cell::RefCell<Vec<(u64, Option<String>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// `window` closed: it shows nothing any more.
pub fn closed(window: u64) {
    if let Some(state) = STATE.get() {
        state.closed(window);
    }
}

/// What a clicked notification opens.
pub fn clicked(tag: &str) -> Option<Opens> {
    STATE.get()?.clicked(tag)
}

/// The pane a clicked notification of the Assistant opens: on its conversation, when it has one.
pub fn agent_clicked(tag: &str) -> Option<Option<String>> {
    STATE.get()?.agent_clicked(tag)
}

/// The page a clicked notification of the organization opens (`path_notices.rs`): Gateway's app path, when it has one.
pub fn nexus_clicked(tag: &str) -> Option<Option<String>> {
    STATE.get()?.nexus_clicked(tag)
}

/// One of the organization's notifications (`path_notices.rs`), as the Nexus app's `show_opening`: shown whatever has
/// the focus, when its group is on for this computer and no pause holds. The loop checks the old all-groups switch
/// itself; "Sessions" does not mute it.
pub fn nexus(notice: nexus_desktop_core::path_notices::Notice) {
    if let Some(state) = STATE.get() {
        state.nexus(notice);
    }
}

/// The Assistant's notification: an answer or an approval waits (`kind`), shown only
/// while no app window has the focus, its switch is on and no pause holds. It never carries the reply's words. Its
/// title names the Assistant (`assistant`, always Nexus: A13, A17).
pub fn agent(kind: &str, conversation: Option<String>, assistant: &str) {
    if let Some(state) = STATE.get() {
        state.agent(kind, conversation, assistant);
    }
}

/// Settings' "Send a test": one notification, whatever the rules say, so the person sees how this computer shows them.
pub fn test() {
    if let Some(state) = STATE.get()
        && let Some(tag) = state.tag("test")
    {
        let _ = state.out.unbounded_send(Shown {
            tag,
            title: "Nexus".into(),
            body: "Notifications from Nexus reach this computer.".into(),
            actions: Vec::new(),
        });
    }
}

/// The person's settings, read at each notification so a change applies at once.
#[cfg(not(any(test, feature = "test-support")))]
fn settings() -> Settings {
    crate::desktop_settings::load()
}

/// Tests do not read the person's own settings.
#[cfg(any(test, feature = "test-support"))]
fn settings() -> Settings {
    Settings::default()
}

/// Now, in Unix milliseconds: what a pause's end is compared with.
fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// GPUI's [`Notifier`], over the window's state and the UI thread's queue.
#[derive(Clone, Copy, Default)]
pub struct GpuiNotifier;

impl Notifier for GpuiNotifier {
    fn looking_at(&self, thread_id: &str) -> bool {
        STATE.get().is_some_and(|state| state.looking_at(thread_id))
    }

    fn show(&self, machine: Option<&str>, thread_id: &str, title: &str, body: &str) {
        self.show_as(Moment::NeedsYou, machine, thread_id, title, body);
    }

    fn show_as(&self, moment: Moment, machine: Option<&str>, thread_id: &str, title: &str, body: &str) {
        if let Some(state) = STATE.get() {
            let title = headline(machine, thread_id, title);
            state.show(moment, machine, thread_id, &title, body, false, Buttons::default());
        }
    }
}

/// A session's moment (`notify::message`), with its event's buttons ([`buttons`]): an approval's or a question's.
pub fn show_moment(moment: Moment, machine: Option<&str>, thread_id: &str, title: &str, body: &str, buttons: Buttons) {
    // Heard from a connected machine, whether or not the rules show it: Gateway's copy of it is skipped
    // (`nexus_desktop_core::session_echo`).
    if let Some(machine) = machine {
        nexus_desktop_core::session_echo::record(moment, machine, thread_id);
    }
    if let Some(state) = STATE.get() {
        let title = headline(machine, thread_id, title);
        state.show(moment, machine, thread_id, &title, body, false, buttons);
    }
}

/// A pull request change (`pr_watch.rs`): a click opens the session's pull request page.
pub fn show_pull(moment: Moment, machine: Option<&str>, thread_id: &str, title: &str, body: &str) {
    if let Some(state) = STATE.get() {
        let title = headline(machine, thread_id, title);
        state.show(moment, machine, thread_id, &title, body, true, Buttons::default());
    }
}

/// "Mute" on the notification tagged `tag`: its session's later moments stay quiet, but for the ones that need the
/// person. Settings › Notifications lists it, with Unmute.
pub fn mute(tag: &str) -> Result<(), String> {
    let opens = clicked(tag).ok_or("That notification is gone.")?;
    crate::desktop_settings::update(|settings| {
        settings
            .notification_rules
            .mute(&opens.thread_id, &opens.title, now_ms());
        Ok(())
    })
    .map(|_| ())
}

/// The buttons a session's notification offers, by its moment: an approval's own (`buttons`), "Mute" for a moment
/// muting quiets, and "Send to the agent" for a pull request change the agent was not sent.
fn with_moment_buttons(moment: Moment, mut buttons: Buttons) -> Buttons {
    match moment {
        Moment::NeedsYou => {}
        Moment::PullRequest { taken: false } => buttons.shown.extend([(SEND, "Send to the agent"), (MUTE, "Mute")]),
        Moment::Finished | Moment::Error | Moment::PullRequest { taken: true } => buttons.shown.push((MUTE, "Mute")),
    }
    buttons
}

/// A session of this computer as its store holds it, and its project's name. None when the store has no such session.
fn local_session(thread_id: &str) -> Option<(ThreadSummary, Option<String>)> {
    let store = crate::local_store::open_in(&crate::paths::data_dir()?).ok()??;
    let session = store.thread(thread_id).ok()??.summary;
    let project = store
        .project(&session.project_id)
        .ok()
        .flatten()
        .map(|project| project.name);
    Some((session, project))
}

/// The title of a session's notification: its name (else its title, else `title`) and its project. A remote
/// session's caller names it itself (`machines.rs`), from what its server pushed.
fn headline(machine: Option<&str>, thread_id: &str, fallback: &str) -> String {
    if machine.is_some() {
        return match fallback.trim() {
            "" => nexus_desktop_core::notify::UNTITLED.to_string(),
            named => named.to_string(),
        };
    }
    match local_session(thread_id) {
        Some((session, project)) => title(Some(&session), fallback, project.as_deref(), None),
        None => title(None, fallback, None, None),
    }
}

impl State {
    fn new() -> (State, UnboundedReceiver<Shown>) {
        let (out, shown) = unbounded();
        let state = State {
            seen: Mutex::default(),
            out,
            opens: Mutex::default(),
            agent_opens: Mutex::default(),
            nexus_opens: Mutex::default(),
            next: Mutex::new(0),
        };
        (state, shown)
    }

    /// Notes what `window` shows. The session the person newly looks at, for the pull request watch's "Needs you".
    fn viewing(&self, window: u64, focused: bool, on_screen: Option<&str>) -> Option<String> {
        let mut windows = self.seen.lock().ok()?;
        let seen = windows.entry(window).or_default();
        let changed = seen.on_screen.as_deref() != on_screen || seen.focused != focused;
        seen.focused = focused;
        seen.on_screen = on_screen.map(String::from);
        on_screen.filter(|_| changed && focused).map(String::from)
    }

    fn closed(&self, window: u64) {
        if let Ok(mut windows) = self.seen.lock() {
            windows.remove(&window);
        }
    }

    fn clicked(&self, tag: &str) -> Option<Opens> {
        self.opens.lock().ok()?.get(tag).cloned()
    }

    fn agent_clicked(&self, tag: &str) -> Option<Option<String>> {
        self.agent_opens.lock().ok()?.get(tag).cloned()
    }

    fn nexus_clicked(&self, tag: &str) -> Option<Option<String>> {
        self.nexus_opens.lock().ok()?.get(tag).cloned()
    }

    fn nexus(&self, notice: nexus_desktop_core::path_notices::Notice) {
        if !notify_rules::organization_allowed(&settings(), notice.group.as_deref(), now_ms()) {
            return;
        }
        let Some(tag) = self.tag("nexus") else { return };
        if let Ok(mut opens) = self.nexus_opens.lock() {
            opens.insert(tag.clone(), notice.opens);
        }
        let _ = self.out.unbounded_send(Shown {
            tag,
            title: notice.title,
            body: notice.body,
            actions: Vec::new(),
        });
    }

    fn looking_at(&self, thread_id: &str) -> bool {
        self.seen
            .lock()
            .is_ok_and(|windows| looking(&windows) == (true, Some(thread_id.to_string())))
    }

    /// The next tag under `prefix`: `session:3`, `agent:4`.
    fn tag(&self, prefix: &str) -> Option<String> {
        let mut next = self.next.lock().ok()?;
        *next += 1;
        Some(format!("{prefix}:{next}"))
    }

    fn agent(&self, kind: &str, conversation: Option<String>, assistant: &str) {
        let Some((title, body)) = nexus_desktop_core::agent::named_notice(kind, assistant) else {
            return;
        };
        let focused = match self.seen.lock() {
            Ok(windows) => looking(&windows).0,
            Err(_) => return,
        };
        if focused || !notify_rules::assistant_allowed(&settings(), now_ms()) {
            return;
        }
        let Some(tag) = self.tag("agent") else { return };
        if let Ok(mut opens) = self.agent_opens.lock() {
            opens.insert(tag.clone(), conversation);
        }
        let _ = self.out.unbounded_send(Shown {
            tag,
            title,
            body: body.into(),
            actions: Vec::new(),
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn show(
        &self,
        moment: Moment,
        machine: Option<&str>,
        thread_id: &str,
        title: &str,
        body: &str,
        pull: bool,
        buttons: Buttons,
    ) {
        let (focused, on_screen) = match self.seen.lock() {
            Ok(windows) => looking(&windows),
            Err(_) => return,
        };
        let allowed = notify_rules::allowed(&settings(), moment, machine.is_some(), thread_id, now_ms());
        if !wanted(allowed, focused, on_screen.as_deref(), &screen_key(machine, thread_id)) {
            return;
        }
        let buttons = with_moment_buttons(moment, buttons);
        let Some(tag) = self.tag("session") else { return };
        // A server's session opens by its id too: ids are unique across machines.
        if let Ok(mut opens) = self.opens.lock() {
            opens.insert(
                tag.clone(),
                Opens {
                    thread_id: thread_id.to_string(),
                    pull,
                    allows: buttons.allows,
                    title: title.to_string(),
                },
            );
        }
        let _ = self.out.unbounded_send(Shown {
            tag,
            title: title.to_string(),
            body: body.to_string(),
            actions: buttons.shown,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_on_screen_is_not_notified_and_a_click_opens_the_others() {
        // Its own state, not the app's: other tests notify too (a socket test's secret request), and their
        // notifications would land in this queue between two reads.
        let (state, mut shown) = State::new();
        assert_eq!(
            state.viewing(1, true, Some("t-1")),
            Some("t-1".into()),
            "the session newly looked at reaches the pull request watch"
        );
        // A second window, not focused, shows another session: the focused one still counts.
        state.viewing(2, false, Some("t-2"));
        assert!(state.looking_at("t-1"));
        assert!(!state.looking_at("t-2"));
        state.show(
            Moment::Finished,
            None,
            "t-1",
            "Fix the tests",
            "Finished",
            false,
            Buttons::default(),
        );
        let ls = WbEvent::Approval {
            request_id: "r-7".into(),
            tool_use_id: None,
            tool: "Bash".into(),
            input: serde_json::json!({ "command": "ls" }),
            description: None,
            suggestions: vec![],
            parent: None,
        };
        state.show(
            Moment::NeedsYou,
            None,
            "t-2",
            "Write the docs",
            "Wants to run: ls",
            false,
            buttons(&ls),
        );
        let first = shown.try_recv().expect("t-2 is shown");
        assert_eq!(first.title, "Write the docs");
        assert_eq!(
            first.actions,
            vec![(ALLOW, "Allow once"), ("open", "Open")],
            "no Mute: muting never quiets a moment that needs the person"
        );
        assert_eq!(
            state.clicked(&first.tag),
            Some(Opens {
                thread_id: "t-2".into(),
                pull: false,
                allows: Some("r-7".into()),
                title: "Write the docs".into(),
            }),
            "its Allow once answers that request"
        );
        // A pull request change opens the session's pull request page, and offers to send it to the agent.
        state.show(
            Moment::PullRequest { taken: false },
            None,
            "t-2",
            "Write the docs",
            "A check failed",
            true,
            Buttons::default(),
        );
        let pull = shown.try_recv().expect("shown");
        assert_eq!(state.clicked(&pull.tag).map(|opens| opens.pull), Some(true));
        assert_eq!(pull.actions, vec![(SEND, "Send to the agent"), (MUTE, "Mute")]);
        assert!(shown.try_recv().is_err(), "t-1 was on screen");
        // The agent was sent it: the default level stays quiet.
        state.show(
            Moment::PullRequest { taken: true },
            None,
            "t-2",
            "Write the docs",
            "A check failed. Sent to the agent.",
            true,
            Buttons::default(),
        );
        assert!(shown.try_recv().is_err(), "the agent has it");
        // The window lost the focus: the session on screen is notified too.
        state.viewing(1, false, Some("t-1"));
        assert!(!state.looking_at("t-1"));
        // The second window takes the focus: its session is the one looked at, until it closes.
        state.viewing(2, true, Some("t-2"));
        assert!(state.looking_at("t-2"));
        state.closed(2);
        assert!(!state.looking_at("t-2"));
        state.show(
            Moment::Finished,
            Some("box"),
            "t-1",
            "Fix the tests",
            "Finished",
            false,
            Buttons::default(),
        );
        let remote = shown.try_recv().expect("shown");
        assert_eq!(remote.actions, vec![(MUTE, "Mute")], "a finished turn can be muted");
        assert_eq!(
            state.clicked(&remote.tag).map(|opens| opens.thread_id),
            Some("t-1".into()),
            "a server's session opens here too"
        );

        // The Assistant's: only while no window has the focus, with no words of the reply, and a click opens its pane.
        state.viewing(1, true, None);
        state.agent("answer", Some("c1".into()), "Nexus");
        assert!(shown.try_recv().is_err(), "a focused window shows the answer itself");
        state.viewing(1, false, None);
        state.agent("the answer text", None, "Nexus");
        assert!(shown.try_recv().is_err(), "only an answer or an approval");
        state.agent("approval", Some("c1".into()), "Ada");
        let approval = shown.try_recv().expect("shown");
        // The core's words (`nexus_desktop_core::agent::named_notice`), with the Assistant's name in the title.
        let (title, body) = nexus_desktop_core::agent::named_notice("approval", "Ada").expect("an approval's notice");
        assert_eq!(
            (approval.title.as_str(), approval.body.as_str()),
            (title.as_str(), body)
        );
        assert_eq!(approval.title, "Ada needs your approval");
        assert_eq!(state.agent_clicked(&approval.tag), Some(Some("c1".into())));
        assert_eq!(state.clicked(&approval.tag), None, "it opens no Code session");

        // The organization's: shown even with a window focused, and a click opens its page.
        state.viewing(1, true, None);
        state.nexus(nexus_desktop_core::path_notices::Notice {
            title: "Payment failed".into(),
            body: "Update the card.".into(),
            opens: Some("/app?next=%2Fbilling".into()),
            kind: "payment_failed".into(),
            group: Some("usage_and_billing".into()),
            event_id: String::new(),
        });
        let nexus = shown.try_recv().expect("shown");
        assert_eq!(
            (nexus.title.as_str(), nexus.body.as_str()),
            ("Payment failed", "Update the card.")
        );
        assert_eq!(
            state.nexus_clicked(&nexus.tag),
            Some(Some("/app?next=%2Fbilling".into()))
        );
        assert_eq!(state.clicked(&nexus.tag), None);
        assert_eq!(state.agent_clicked(&nexus.tag), None);
    }
}
