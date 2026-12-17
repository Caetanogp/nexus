//! The Nexus app's words and rules for its cloud screens (`workbench/cloud-state.ts`, `cloud-ui.tsx`, `archive.ts`):
//! how a cloud session's machine reads, its one line while it comes up and the queue's line, the setup's checks, the
//! repository picker's order, Settings › Cloud's lines, what ending a session says, and the session's Cloud panel
//! (`cloud-actions.tsx`).

use gpui_kit::SharedString;
use nexus_desktop_ui::i18n::tr;
use nexus_remote::machine::Status;
use nexus_workbench::cloud_agent::cloud_agent;
use nexus_workbench::event::{SessionAgent, Via};

use super::RECONNECTING as RETRY_STEP;
use super::{CloudInfo, CloudProgress, CloudRepo, CloudState, CloudStep, WAKING};
use crate::machine_view::{Action, StatusView, Tone, status_view};
use crate::machines::CloudView;

const DAY: i64 = 86_400_000;

/// How a cloud machine reads in the sidebar, the pickers and Settings: by its provider state first (asleep, waking),
/// then by its connection once it runs (`cloudView`).
pub fn cloud_view(info: &CloudInfo, status: &Status, now: i64) -> StatusView {
    let view = |label, tone, detail: Option<String>, action| StatusView {
        label,
        tone,
        detail,
        action,
    };
    if resizing(info) {
        return view(
            "Restarting on a bigger machine",
            Tone::Busy,
            Some("It ran out of memory. The session continues once it is back.".into()),
            None,
        );
    }
    match info.state {
        // A connected link is the truth: Gateway's 30-second list can still say it starts.
        CloudState::Queued | CloudState::Creating | CloudState::Starting
            if matches!(status, Status::Connected { update: None, .. }) =>
        {
            view("Ready", Tone::Ok, None, None)
        }
        CloudState::Queued => view(
            "Waiting for a machine",
            Tone::Busy,
            Some(queue_line(info.queued_until, now)),
            None,
        ),
        CloudState::Creating => view("Creating…", Tone::Busy, None, None),
        CloudState::Starting => view("Waking…", Tone::Busy, Some("Waking takes a few seconds.".into()), None),
        CloudState::Stopping => view("Going to sleep…", Tone::Busy, None, None),
        // Asleep reads as a quiet mark only: the person never has to think about it. Sending a message wakes it.
        CloudState::Sleeping => view("Asleep", Tone::Off, None, None),
        CloudState::Failed => view(
            "Failed",
            Tone::Warn,
            Some(
                info.error
                    .as_deref()
                    .map(|error| cloud_error(None, error))
                    .unwrap_or_else(|| "This cloud machine stopped working. Try again.".into()),
            ),
            Some(Action::Retry),
        ),
        CloudState::Gone => view(
            "Deleted",
            Tone::Off,
            Some(
                "It no longer exists at the cloud provider: its disk was deleted after 14 days asleep, or someone deleted it.".into(),
            ),
            None,
        ),
        CloudState::Ready => match status {
            Status::Connected { update: None, .. } => view("Ready", Tone::Ok, None, None),
            Status::Closed => view("Offline", Tone::Off, None, Some(Action::Retry)),
            // Its link: the relay's or Gateway's words, never ssh's. The host is set up in the start's own steps.
            Status::Unreachable { error, .. } => view("Offline", Tone::Off, Some(cloud_error(None, error)), Some(Action::Retry)),
            Status::Connecting { attempt: 1 } => view("Connecting…", Tone::Busy, None, None),
            other => status_view(other),
        },
    }
}

/// Whether Gateway is restarting it on a bigger size, after it ran out of memory.
pub fn resizing(info: &CloudInfo) -> bool {
    info.stop_reason.as_deref() == Some("resize")
        && !matches!(info.state, CloudState::Ready | CloudState::Failed | CloudState::Gone)
}

/// "Waiting for a machine (about 3 min)": the line a queued session shows. Without an estimate, no time.
pub fn queue_line(queued_until: Option<i64>, now: i64) -> String {
    match queued_until {
        None => "Waiting for a machine".into(),
        Some(until) => {
            let minutes = ((until - now) as f64 / 60_000.0).ceil().max(1.0) as i64;
            format!("Waiting for a machine (about {minutes} min)")
        }
    }
}

/// Whether the machine is asleep or going to sleep. Opening one of its sessions or their tabs, or typing in the
/// composer, does not wake it. Sending a message or Wake does (`workspace/cloud_asleep.rs`).
pub fn is_asleep(info: &CloudInfo) -> bool {
    matches!(info.state, CloudState::Sleeping | CloudState::Stopping)
}

/// Whether to show the step: something is being created or woken, or stopped on an error.
pub fn shows_steps(progress: Option<&CloudProgress>) -> bool {
    progress.is_some_and(|progress| progress.error.is_some() || progress.step != CloudStep::Ready)
}

/// A cloud session's machine on its way (`CloudMachineProgress`): its title, whether its step shows, and why it
/// failed. None once the machine runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coming {
    pub title: String,
    pub steps: bool,
    pub failed: Option<String>,
}

pub fn coming(machine: &CloudView, now: i64) -> Option<Coming> {
    let info = &machine.info;
    let progress = machine.progress.as_ref();
    let queued = info.state == CloudState::Queued;
    let restarting = resizing(info);
    let asleep = is_asleep(info);
    // A machine whose link is connected runs: a step or a state still on its way is history.
    if matches!(machine.status, Status::Connected { .. }) {
        return None;
    }
    let failed = progress.is_some_and(|progress| progress.error.is_some()) || info.state == CloudState::Failed;
    // A sleeping machine is not on its way until something wakes it: its wake's steps show then.
    if !queued && !restarting && !failed && !shows_steps(progress) {
        return None;
    }
    // A wake reads as one through all its steps: the provider's state says Starting then, not Sleeping.
    let waking = asleep || progress.is_some_and(|progress| progress.wake);
    let title = if queued {
        queue_line(info.queued_until, now)
    } else if restarting {
        tr("Restarting on a bigger machine").into()
    } else if waking {
        tr(WAKING).into()
    } else if failed {
        tr("The machine did not start").into()
    } else {
        starting()
    };
    let error = progress
        .and_then(|progress| {
            let words = progress.code.as_deref().and_then(|code| refusal(0, code));
            words
                .map(String::from)
                .or_else(|| progress.error.as_deref().map(|error| cloud_error(None, error)))
        })
        .or_else(|| cloud_view(info, &machine.status, now).detail);
    Some(Coming {
        title,
        steps: !queued && !restarting && shows_steps(progress),
        failed: failed.then(|| error.unwrap_or_default()),
    })
}

/// How a step reads in the one-line status of a session whose machine comes up: "Starting a machine · Connecting".
pub fn step_line(step: CloudStep) -> SharedString {
    match step {
        CloudStep::Create => tr("Creating"),
        CloudStep::Start => tr("Starting"),
        CloudStep::Ssh => tr("Connecting"),
        CloudStep::Setup => tr("Preparing"),
        CloudStep::Install => tr("Installing Nexus"),
        CloudStep::Connect => tr("Starting Nexus"),
        CloudStep::Ready => tr("Ready"),
    }
}

/// The one line above a cloud session's composer while its machine comes up, in place of the steps' card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartLine {
    /// On its way: what it does now.
    Busy(String),
    /// Stopped: why. Try again and End follow it.
    Failed(String),
}

/// The line while it starts, in English; [`starting`] gives it in the interface's language.
const STARTING: &str = "Starting a machine";

/// The line once the machine runs and Gateway starts the session there, in English; [`starting_session`] gives it in
/// the interface's language.
const STARTING_SESSION: &str = "Starting the session";

/// The line while it starts.
fn starting() -> String {
    tr(STARTING).into()
}

/// The line once the machine runs and Gateway starts the session there.
fn starting_session() -> String {
    tr(STARTING_SESSION).into()
}

/// The line of a machine on its way (`coming`), in short: the queue's line, a wake or a restart, the step it is at,
/// or why it failed. None once it runs.
pub fn machine_line(machine: &CloudView, now: i64) -> Option<StartLine> {
    let coming = coming(machine, now)?;
    if let Some(failed) = coming.failed {
        return Some(StartLine::Failed(if failed.is_empty() { coming.title } else { failed }));
    }
    let step = machine.progress.as_ref().filter(|_| coming.steps);
    Some(StartLine::Busy(match step {
        // Waiting out an error that heals: it says so, not the step it waits at.
        Some(progress) if progress.detail.as_deref() == Some(RETRY_STEP) => {
            format!("{} · {RETRY_STEP}", coming.title)
        }
        Some(progress) => format!("{} · {}", coming.title, step_line(progress.step)),
        None => coming.title,
    }))
}

/// `line` once the host reports its step `running`: the session starts on the machine then, whatever the machine's own
/// line still says, and the line names that step.
pub fn with_step(line: StartLine, running: Option<&str>) -> StartLine {
    match (line, running) {
        (StartLine::Busy(_), Some(step)) => StartLine::Busy(format!("{STARTING_SESSION} · {step}")),
        (line, _) => line,
    }
}

/// The line of a new cloud session while it starts: why its start failed (`failed`), else its machine's line; before
/// Gateway answered with a machine, that one is on its way, and once it runs, Gateway starts the session there.
///
/// A start that goes on after a restart (`reconnecting`) says so until its machine is reached: what the machine does,
/// when it still comes up or wakes, else that the app finds its way back to it.
pub fn start_line(machine: Option<&CloudView>, failed: Option<&str>, reconnecting: bool, now: i64) -> StartLine {
    if let Some(failed) = failed {
        return StartLine::Failed(failed.to_string());
    }
    if reconnecting && machine.is_none_or(|machine| matches!(machine.info.state, CloudState::Ready)) {
        return StartLine::Busy(RECONNECTING.into());
    }
    match machine {
        None => StartLine::Busy(starting()),
        Some(machine) => machine_line(machine, now).unwrap_or_else(|| StartLine::Busy(starting_session())),
    }
}

/// The line of a start that goes on after a restart, until its machine is reached.
pub const RECONNECTING: &str = "Reconnecting to the machine · the message is running there";

/// Under the first message of a session whose machine is not ready yet.
pub const SENDS_WHEN_READY: &str = "Sends when the machine is ready";

/// A setup token lasts a year (`claude setup-token`); the app warns from 11 months on.
const TOKEN_DAYS: i64 = 365;
const TOKEN_WARN_DAYS: i64 = 335;

/// The days a cloud approval saved at `saved_at` has left (0 or less once ended), from its last month on; None before.
pub fn approval_days_left(saved_at: i64, now: i64) -> Option<i64> {
    let age = (now - saved_at).div_euclid(DAY);
    (age >= TOKEN_WARN_DAYS).then_some(TOKEN_DAYS - age)
}

/// When the saved Claude token needs replacing: None while it is fine.
pub fn token_warning(saved_at: Option<i64>, now: i64) -> Option<String> {
    let left = approval_days_left(saved_at?, now)?;
    Some(if left > 0 {
        format!(
            "Expires in {left} day{}, make a new one.",
            if left == 1 { "" } else { "s" }
        )
    } else {
        "Expired, make a new one.".into()
    })
}

/// The repositories matching `query` (in `owner/name`), most recently pushed first (`pickRepos`).
pub fn pick_repos(repos: &[CloudRepo], query: &str) -> Vec<CloudRepo> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut picked: Vec<CloudRepo> = repos
        .iter()
        .filter(|repo| {
            let name = repo.name.to_lowercase();
            words.iter().all(|word| name.contains(word))
        })
        .cloned()
        .collect();
    picked.sort_by(|a, b| {
        b.pushed_at
            .unwrap_or(-1)
            .cmp(&a.pushed_at.unwrap_or(-1))
            .then_with(|| a.name.cmp(&b.name))
    });
    picked
}

/// Settings › Cloud's steps: the sign-ins every new machine gets from this computer.
pub use nexus_workbench::cloud_agent::Check;

/// The steps a cloud session with `agent` needs (`checksFor`): its own file under nexus-workbench's `cloud_agent` says.
pub fn checks_for(agent: SessionAgent) -> &'static [Check] {
    cloud_agent(agent).checks()
}

/// A new cloud session's start, as the steps it needs depend on it: who pays, and whether it has a repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Start {
    /// Who pays for the session: only the person's own plan sends its sign-in to the machine.
    pub via: Via,
    /// Whether the start has a repository: only then does its machine need GitHub.
    pub repository: bool,
}

/// The steps still to do for `agent` at `start`, from this computer's account: the agent's own steps, cut to those
/// this start uses. The plan's sign-in goes only where the person's own plan runs, and GitHub only when the start has a
/// repository.
pub fn missing(agent: SessionAgent, start: Start, claude: bool, github: bool) -> Vec<Check> {
    let plan = start.via == Via::Subscription && cloud_agent(agent).plan_sign_in().is_some();
    checks_for(agent)
        .iter()
        .copied()
        .filter(|check| match check {
            Check::Claude => plan && !claude,
            Check::Github => start.repository && !github,
        })
        .collect()
}

/// True when `agent` paid by `via` can't run on a cloud machine (`cloudPlanRefused`).
pub fn plan_refused(agent: SessionAgent, via: Via) -> bool {
    plan_refused_line(agent, via).is_some()
}

/// Why a new cloud session with `agent` paid by `via` can't start; `None` when it can ([`plan_refused`]). Each
/// agent's own file under nexus-workbench's `cloud_agent` says.
pub fn plan_refused_line(agent: SessionAgent, via: Via) -> Option<&'static str> {
    cloud_agent(agent).refused(via)
}

/// Why the organization can't start a cloud machine: Gateway's 403 `cloud_not_enabled`.
const NOT_ENABLED: &str = "Cloud machines aren't turned on for this organization yet.";

/// Why the person's role can't use cloud machines: any other 403.
const ROLE: &str = "Your role in this organization can't use cloud machines. Ask an admin if you need one.";

pub use nexus_workbench::linked::cloud::words::refusal;
use nexus_workbench::linked::cloud::words::start_refusal;

/// Keep app messages, but never display raw machine, upload or agent errors. Gateway refusals use `refused`.
pub fn start_failure(start: &super::CloudStart, error: &str) -> String {
    use super::{
        Step,
        project_start::{NOT_STARTED, STOPPED},
        stuck_error,
    };
    if start.thread().is_some() {
        return "The session started. Check its messages before you send anything again.".into();
    }
    if error == stuck_error(Step::Booting) || error == stuck_error(Step::Connecting) {
        return error.into();
    }
    match error {
        NOT_STARTED
        | STOPPED
        | "The machine for this session was deleted."
        | "Nexus started the session but named no machine for it." => error,
        _ if error.starts_with("The session ended before it started") => {
            "The session ended before it started. Try again."
        }
        _ if start.run.machine().is_some() => "The cloud machine could not start. Try again.",
        _ => "Nexus could not confirm the start. Check your sessions before you send the message again.",
    }
    .into()
}

/// A start refusal keeps the remedy for the Gateway code. An unknown code uses the HTTP status.
pub fn refused(error: &nexus_cloud::Error) -> String {
    match error {
        nexus_cloud::Error::Api { status, .. } => start_refusal(*status, error.code()).into(),
        nexus_cloud::Error::OverBudget => start_refusal(402, error.code()).into(),
        nexus_cloud::Error::NotFound => start_refusal(404, None).into(),
        nexus_cloud::Error::Unauthorized(_) => start_refusal(401, None).into(),
        nexus_cloud::Error::RateLimited { .. } => start_refusal(429, None).into(),
        nexus_cloud::Error::DataExpired => error.to_string(),
        nexus_cloud::Error::Other(line) if line == "Sign in to Nexus to use your cloud machine." => line.clone(),
        nexus_cloud::Error::Network(_) | nexus_cloud::Error::Other(_) => start_refusal(0, None).into(),
    }
}

/// What a person reads when the cloud machine's link or Gateway's answer is not a sentence they can act on.
pub const CANT_REACH: &str = "Can't reach the cloud machine right now. Try again in a moment.";

/// A cloud machine's error in plain words: Gateway's code first, when the app knows it, then `error` itself when it
/// is the app's own sentence. Transport and parser noise ("HTTP 502", "connection reset", a serde error, a bare
/// `sandbox_not_ready` code) reads as [`CANT_REACH`].
pub fn cloud_error(code: Option<&str>, error: &str) -> String {
    if let Some(words) = code.and_then(|code| refusal(0, code)) {
        return words.into();
    }
    let error = error.trim();
    if error.is_empty() || is_noise(error) {
        return CANT_REACH.into();
    }
    error.into()
}

/// Words no person can act on: from the HTTP client, the socket, the JSON parser, or a code with no sentence.
fn is_noise(error: &str) -> bool {
    const NOISE: [&str; 17] = [
        "http ",
        "http/",
        "refused:",
        "sandbox_",
        "connection reset",
        "connection refused",
        "connection closed",
        "broken pipe",
        "timed out",
        "os error",
        "answer was lost",
        "error sending request",
        "gateway is unreachable",
        " at line ",
        "missing field",
        "invalid type",
        "eof while parsing",
    ];
    let lower = error.to_lowercase();
    let bare_code = !error.contains(' ') && error.contains('_');
    bare_code || NOISE.iter().any(|noise| lower.contains(noise))
}

/// Settings › Cloud's GitHub step once it is done, before its dates: through the person's GitHub connector, or the
/// sign-in this computer saved (`CloudAccount.github.via`).
pub fn github_step_line(user: Option<&str>, via: Option<&str>) -> String {
    let status = match via {
        Some("connector") => "Connected through the GitHub connector",
        _ => "Signed in",
    };
    match user.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => format!("{status} as @{name}"),
        None => status.to_string(),
    }
}

/// The one line Settings › Cloud shows instead of the checklist when cloud machines are unavailable.
pub fn unavailable_line(reason: Option<&str>) -> &'static str {
    match reason {
        Some("not_enabled" | "cloud_not_enabled") => NOT_ENABLED,
        Some("not_allowed") => ROLE,
        Some("signed_out") => "Sign in to Nexus to use a cloud machine.",
        Some("degraded") => {
            "Cloud machines are having trouble right now. Nexus keeps trying, and this goes away when they're back."
        }
        _ => "Cloud machines aren't available on this Nexus yet.",
    }
}

/// The person's cloud sessions by where their machines stand: running (or on the way), and asleep.
pub fn session_counts(machines: &[CloudView]) -> (usize, usize) {
    machines
        .iter()
        .filter(|machine| !matches!(machine.info.state, CloudState::Gone | CloudState::Failed))
        .fold((0, 0), |(running, asleep), machine| {
            if is_asleep(&machine.info) && !resizing(&machine.info) {
                (running, asleep + 1)
            } else {
                (running + 1, asleep)
            }
        })
}

/// "2 sessions running, 1 asleep".
pub fn counts_line((running, asleep): (usize, usize)) -> String {
    format!(
        "{running} session{} running, {asleep} asleep",
        if running == 1 { "" } else { "s" }
    )
}

/// A new cloud session's title: its first message's first line, cut at 80 characters.
pub fn session_title(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or_default().trim();
    if line.is_empty() {
        return "Cloud session".into();
    }
    if line.chars().count() <= 80 {
        return line.to_string();
    }
    let cut: String = line.chars().take(79).collect();
    format!("{}…", cut.trim_end())
}

/// What ending a cloud session does: archive or delete. Both delete its machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Archive,
    Delete,
}

/// The one question before a machine goes with commits that are on no remote (`unpushedText`, for one session).
pub fn unpushed_text(title: &str, unpushed: &[String], end: End) -> String {
    let doing = match end {
        End::Archive => "Archiving deletes its machine and them",
        End::Delete => "Deleting it deletes its machine and them",
    };
    format!(
        "\u{201c}{title}\u{201d} has commits that aren\u{2019}t on GitHub: {}. {doing}.",
        unpushed.join("; ")
    )
}

/// The question's action: "Archive anyway" or "Delete anyway".
pub fn anyway(end: End) -> &'static str {
    match end {
        End::Archive => "Archive anyway",
        End::Delete => "Delete anyway",
    }
}

/// What the notice says once the cloud session called `title` is gone (`endedText`).
pub fn ended_text(title: &str, end: End) -> String {
    match end {
        End::Archive => format!("Archived \u{201c}{title}\u{201d}"),
        End::Delete => format!("Deleted \u{201c}{title}\u{201d}"),
    }
}

/// The Code top bar's Cloud button's tip (`CloudActions`).
pub fn panel_tip(label: &str) -> String {
    format!("Cloud · {label}. Preview, share and watch")
}

/// The Cloud panel's title while its machine does not run: "Cloud is asleep".
pub fn panel_waiting(label: &str) -> String {
    format!("Cloud is {}", label.to_lowercase())
}

/// The Cloud panel's line under that title.
pub const PANEL_WAITING_NOTE: &str = "Its ports and desktop show once it is running.";

/// The Cloud panel while it asks the machine for its ports.
pub const PANEL_CHECKING: &str = "Checking the machine…";

/// The Cloud panel when nothing listens on a port.
pub const PANEL_NO_PORTS: &str = "Nothing listens on a port yet. Ask the agent to start the dev server.";

/// The Cloud panel's line after a share link for `port` was made: "Link copied." while the copy is fresh.
pub fn shared_line(port: u16, copied: bool) -> String {
    let copied = if copied { "Link copied. " } else { "" };
    format!("{copied}Anyone with the link can open port {port}.")
}
