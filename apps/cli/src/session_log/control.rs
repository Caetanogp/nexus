//! Phone control of one CLI run. The run takes only its own thread's commands from this computer's device
//! inbox (`run_thread_control`), so two runs never take each other's. Its thread's lease is enabled only while the
//! agent can apply commands and the person turned Phone control on here (`nexus devices control on`). When the run
//! ends, its lease ends too, so the phone reads the closed terminal as offline.

use std::sync::Arc;
use std::time::Duration;

use nexus_workbench::Workbench;
use nexus_workbench::session_sync::control::Action;
use nexus_workbench::session_sync::control_loop::{Performer, ThreadControl};
use tokio::sync::watch;

/// How often the Codex client tries again to attach.
#[cfg(unix)]
const PASS: Duration = Duration::from_secs(2);
/// How long a closing run waits for Gateway to take the lease's end. Otherwise the lease lapses in 45 seconds.
const END: Duration = Duration::from_secs(3);

/// What [`Performer::perform`] returns.
pub type Performed<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>>;

/// An agent the CLI cannot direct: its runs stay read-only from the phone.
pub struct ReadOnly;

impl Performer for ReadOnly {
    fn ready(&self) -> bool {
        false
    }
    fn perform<'a>(&'a self, _: &'a str, _: Option<i64>, _: Action) -> Performed<'a> {
        Box::pin(async { Err("This terminal session cannot take phone commands.".to_string()) })
    }
}

/// A `nexus claude` run's phone control (`claude_remote`). None elsewhere than on Unix.
#[cfg(unix)]
pub type Claude = crate::claude_remote::control::Control;
#[cfg(not(unix))]
pub type Claude = std::convert::Infallible;

/// How a `nexus grok` run joins its leader (`grok_remote`). None elsewhere than on Unix.
#[cfg(unix)]
pub type Grok = crate::grok_remote::Client;
#[cfg(not(unix))]
pub type Grok = std::convert::Infallible;

/// The run's performer. With a Codex app-server socket, the CLI's client of that server (`codex_remote::client`): it
/// attaches to the conversation once the log knows it, and its live events go to the run's thread. With Claude Code's
/// phone control, that control (`claude_remote::control`), whose approvals go to the run's thread. Otherwise, or when
/// the server is not reachable, the run is read-only from the phone. With OpenCode's server, the CLI's control of it
/// (`opencode_remote::control`), which follows the conversation once the log knows it. With Grok's leader, the CLI's
/// ACP client of it (`grok_remote::control`), which joins the conversation once the log knows it.
#[allow(clippy::too_many_arguments)]
pub async fn performer(
    socket: Option<&std::path::Path>,
    claude: Option<Claude>,
    grok: Option<Grok>,
    opencode: Option<crate::opencode_remote::Api>,
    workbench: &Workbench,
    thread: watch::Receiver<Option<String>>,
    conversation: watch::Receiver<Option<String>>,
    stop: watch::Receiver<bool>,
) -> Arc<dyn Performer> {
    if let Some(api) = opencode {
        let (events, live) = tokio::sync::mpsc::unbounded_channel();
        let control = crate::opencode_remote::control::Control::new(api, events);
        tokio::spawn(log_live(workbench.clone(), thread, live));
        tokio::spawn(control.clone().run(conversation, stop));
        return control;
    }
    #[cfg(unix)]
    if let Some(claude) = claude {
        let (events, live) = tokio::sync::mpsc::unbounded_channel();
        claude.attach_events(events);
        tokio::spawn(log_live(workbench.clone(), thread, live));
        return Arc::new(claude);
    }
    #[cfg(unix)]
    if let Some(grok) = grok {
        let (events, live) = tokio::sync::mpsc::unbounded_channel();
        let control = crate::grok_remote::control::Control::new(grok.cwd(), events);
        tokio::spawn(log_live(workbench.clone(), thread, live));
        tokio::spawn(control.clone().run(move || grok.connect(), conversation, stop));
        return control;
    }
    #[cfg(unix)]
    if let Some(socket) = socket {
        let (events, live) = tokio::sync::mpsc::unbounded_channel();
        if let Ok(client) = crate::codex_remote::client::Client::connect(socket, events).await {
            tokio::spawn(log_live(workbench.clone(), thread, live));
            tokio::spawn(attach(client.clone(), conversation, stop));
            return client;
        }
    }
    #[cfg(not(unix))]
    let _ = (socket, claude, grok, workbench, thread, conversation, stop);
    Arc::new(ReadOnly)
}

/// Logs the performer's live events on the run's thread, once the log knows it.
async fn log_live(
    workbench: Workbench,
    thread: watch::Receiver<Option<String>>,
    mut live: tokio::sync::mpsc::UnboundedReceiver<nexus_workbench::event::WbEvent>,
) {
    while let Some(event) = live.recv().await {
        let local = thread.borrow().clone();
        if let Some(local) = local {
            let _ = workbench.cli_events(&local, &[(super::now_ms(), event)]);
        }
    }
}

/// Attaches the client to the conversation once the log knows it. Codex refuses until the conversation's first turn
/// wrote its rollout, so it tries again at each pass until the run ends.
#[cfg(unix)]
async fn attach(
    client: Arc<crate::codex_remote::client::Client>,
    mut conversation: watch::Receiver<Option<String>>,
    mut stop: watch::Receiver<bool>,
) {
    let id = tokio::select! {
        found = conversation.wait_for(Option::is_some) => match found {
            Ok(id) => id.clone().unwrap_or_default(),
            Err(_) => return,
        },
        _ = stop.wait_for(|stopped| *stopped) => return,
    };
    loop {
        if client.attach(&id).await.is_ok() {
            return;
        }
        tokio::select! {
            _ = tokio::time::sleep(PASS) => {}
            _ = stop.wait_for(|stopped| *stopped) => return,
        }
    }
}

/// Where the run finds its computer's device link: the link host's folder and the computer's store.
pub struct Link {
    pub dir: std::path::PathBuf,
    pub computer: std::path::PathBuf,
    /// The desktop app's link folder.
    pub desktop: Option<std::path::PathBuf>,
}

/// Runs phone control until `stop`, once the run's thread is known, then ends the thread's lease. The device link
/// (`run_thread_link`) runs beside the mailbox: the run attaches to its computer's link host, or hosts it.
pub async fn run(
    workbench: Workbench,
    mut thread: watch::Receiver<Option<String>>,
    performer: Arc<dyn Performer>,
    link: Link,
    mut stop: watch::Receiver<bool>,
) {
    let control = tokio::select! {
        biased;
        _ = stop.wait_for(|stopped| *stopped) => return,
        known = thread.wait_for(Option::is_some) => match known {
            Ok(local) => ThreadControl::new(local.clone().unwrap_or_default()),
            Err(_) => return,
        },
    };
    // Its lease renews beside its commands (`run_thread_control`), so a long command leaves the terminal online. A
    // pass dropped at the run's end is safe: a command is reserved before it runs, and is never run twice.
    let local = control.local().to_string();
    let linked = workbench.run_thread_link(
        local,
        performer.clone(),
        link.dir,
        link.computer,
        link.desktop,
        stop.clone(),
    );
    tokio::select! {
        biased;
        _ = stop.wait_for(|stopped| *stopped) => {}
        () = async { tokio::join!(workbench.run_thread_control(&control, performer.as_ref()), linked); } => {}
    }
    let _ = tokio::time::timeout(END, workbench.control_thread_end(&control)).await;
}
