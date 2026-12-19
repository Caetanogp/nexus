//! A Claude account's cloud approval, on Agents and plans (design: page `pag_XCayg1FnmUri`, boards A1 and A2). Once a
//! Claude account signs in, its card goes on to "Allow cloud sessions" by itself: Nexus runs `claude setup-token`
//! (`nexus_workbench::cloud_approval`), the browser opens, and the person approves there. The token goes straight to
//! the cloud machines' keychain entry for that account (`Cloud::claude_approve`) and is never shown. "Not now" closes
//! the card; the row's "…" menu offers "Allow on Cloud" later, and "Remove from Cloud" once it is allowed.
//!
//! Only while this build runs the cloud machines ([`Ops::available`]). One approval runs at a time, apart from the
//! sign-in's [`super::Plans::busy`]: a sign-in may start while it waits.

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use futures::StreamExt;
use futures::channel::mpsc::UnboundedReceiver;
use futures::future::LocalBoxFuture;
use gpui_kit::*;
use nexus_desktop_sessions::cloud::CloudAccount;
use nexus_workbench::accounts;
use nexus_workbench::cloud_approval::{self, Approval, End, Event};
use nexus_workbench::event::SessionAgent;
use nexus_workbench::plans::PlanUsage;

use super::{Load, Plans, login_key, login_name};
use crate::CloudAccountSaved;

/// Where an approval is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// The browser opened; the person approves there.
    Waiting,
    /// Approved: Nexus saves it.
    Saving,
    /// It ended without an approval, and why.
    Failed(String),
}

/// The approval on the page.
pub struct Approving {
    /// The plan account (None: Claude Code's own login).
    pub account: Option<String>,
    /// Its email, to name whom to approve as.
    pub email: Option<String>,
    pub step: Step,
    /// The page to approve on, for a browser that did not open.
    pub link: Option<String>,
    /// It follows a sign-in that just finished (board A1); else the row's menu started it (A2).
    pub after_sign_in: bool,
    handle: Option<Approval>,
    run: u64,
}

impl Approving {
    /// The login's key ([`login_key`]): the card sits under its row.
    pub fn key(&self) -> String {
        login_key(SessionAgent::Claude, self.account.as_deref())
    }

    pub fn running(&self) -> bool {
        matches!(self.step, Step::Waiting | Step::Saving)
    }
}

/// What the page knows of cloud approvals.
#[derive(Default)]
pub struct CloudApprovals {
    pub approving: Option<Approving>,
    /// The Claude logins, by [`login_key`], with an approval saved.
    pub ready: HashSet<String>,
    /// What the last approval or removal did, under the Claude card.
    pub note: Option<String>,
    /// Which run is the last: what an older one says changes nothing.
    seq: u64,
}

type Start = Rc<dyn Fn(Option<String>) -> Result<(Option<Approval>, UnboundedReceiver<Event>), String>>;
type Save = Rc<dyn Fn(Option<String>, String, String) -> LocalBoxFuture<'static, Result<CloudAccount, String>>>;
type Ready = Rc<dyn Fn(Vec<Option<String>>) -> LocalBoxFuture<'static, HashSet<Option<String>>>>;
type Forget = Rc<dyn Fn(Option<String>) -> LocalBoxFuture<'static, Result<Option<CloudAccount>, String>>>;

/// The approval's work off the page. Tests give their own, so no agent runs and no keychain changes.
#[derive(Clone)]
pub struct Ops {
    /// Whether this build runs the cloud machines.
    pub available: Rc<dyn Fn() -> bool>,
    /// Start `claude setup-token` for a plan account.
    pub start: Start,
    /// Save an approval's token for a plan account, named by its email. Answers the cloud setup with it.
    pub save: Save,
    /// Which of these plan accounts have an approval saved.
    pub ready: Ready,
    /// Remove a plan account's approval. Answers the cloud setup without it; None when there was none.
    pub forget: Forget,
}

impl Ops {
    pub(super) fn local() -> Ops {
        let cloud = nexus_desktop_sessions::cloud::get;
        Ops {
            available: Rc::new(move || cloud().is_some()),
            start: Rc::new(|account| {
                let program = super::find(SessionAgent::Claude)
                    .ok_or_else(|| crate::setup::agent::not_installed(SessionAgent::Claude))?;
                let mut env = super::plan_env(SessionAgent::Claude);
                if let Some(dir) = account_dir(account.as_deref())? {
                    env.insert("CLAUDE_CONFIG_DIR".into(), dir.to_string_lossy().into_owned());
                }
                let (approval, events) = cloud_approval::start(cloud_approval::Request {
                    program,
                    program_args: vec![],
                    env,
                    cwd: super::home(),
                    deadline: cloud_approval::DEADLINE,
                });
                Ok((Some(approval), events))
            }),
            save: Rc::new(move |account, label, token| {
                Box::pin(super::off_thread(move || {
                    let cloud = cloud().ok_or(NOT_HERE)?;
                    cloud.claude_approve(account.as_deref(), &label, &token)
                }))
            }),
            ready: Rc::new(move |accounts| {
                Box::pin(async move {
                    super::off_thread(move || {
                        let Some(cloud) = cloud() else {
                            return Ok(HashSet::new());
                        };
                        Ok(accounts
                            .into_iter()
                            .filter(|account| cloud.claude_approval(account.as_deref()).is_some())
                            .collect())
                    })
                    .await
                    .unwrap_or_default()
                })
            }),
            forget: Rc::new(move |account| {
                Box::pin(super::off_thread(move || {
                    let cloud = cloud().ok_or(NOT_HERE)?;
                    match cloud.claude_approval(account.as_deref()) {
                        Some(nexus_desktop_core::cloud::Approval::Extra(id)) => {
                            cloud.claude_account_remove(&id).map(Some)
                        }
                        Some(nexus_desktop_core::cloud::Approval::Default) => cloud.claude_clear().map(Some),
                        None => Ok(None),
                    }
                }))
            }),
        }
    }

    /// Ops for tests about something else: no cloud here.
    #[cfg(any(test, feature = "test-support"))]
    pub fn inert() -> Ops {
        Ops {
            available: Rc::new(|| false),
            start: Rc::new(|_| Err("no approvals in this test".into())),
            save: Rc::new(|_, _, _| Box::pin(async { Err("no approvals in this test".into()) })),
            ready: Rc::new(|_| Box::pin(async { HashSet::new() })),
            forget: Rc::new(|_| Box::pin(async { Err("no approvals in this test".into()) })),
        }
    }
}

/// Why nothing is saved: this build does not run the cloud machines.
const NOT_HERE: &str = "Cloud machines don't run in this copy of Nexus.";

/// The folder of plan account `account`; None for Claude Code's own login.
fn account_dir(account: Option<&str>) -> Result<Option<PathBuf>, String> {
    let Some(id) = account else { return Ok(None) };
    let root = super::accounts_root().ok_or("This computer has no app data folder.")?;
    accounts::dir(&root, SessionAgent::Claude, id).map(Some)
}

/// Why an approval ended without a token.
pub fn failure(end: &End) -> String {
    match end {
        End::Failed => "Claude wasn't approved for cloud sessions. The browser page was closed or declined.".into(),
        End::TimedOut => "The approval took longer than 10 minutes.".into(),
        End::Cancelled => "The approval was cancelled.".into(),
        End::NotStarted(why) => format!("Claude Code could not start the approval: {why}"),
    }
}

/// The note once an account works on Cloud.
pub fn allowed_note(name: &str) -> String {
    format!("{name} works on Cloud now. Cloud sessions on it need nothing more.")
}

/// The cloud setup after a change here, announced to New session.
fn publish(account: Option<CloudAccount>, cx: &mut App) {
    if let Some(account) = account {
        CloudAccountSaved::publish(account, cx);
    }
}

/// A [`StartApproval`] was approved and saved: the cloud setup with it.
pub struct Approved(pub CloudAccount);

/// The approval a new cloud session waits for when its account has none yet (board S1). New session holds it; dropping
/// it cancels `claude setup-token`.
pub struct StartApproval {
    pub approving: Approving,
    ops: Ops,
    _run: Option<Task<()>>,
}

impl EventEmitter<Approved> for StartApproval {}

impl StartApproval {
    /// Starts the approval of plan account `account` (None: Claude Code's own login), to approve as `email`.
    pub fn start(account: Option<String>, email: Option<String>, cx: &mut Context<Self>) -> Self {
        let ops = Ops::local();
        #[cfg(any(test, feature = "test-support"))]
        let ops = cx
            .try_global::<super::FixtureBackend>()
            .map_or(ops, |fixture| fixture.0.cloud.clone());
        let mut this = StartApproval {
            approving: Approving {
                account,
                email,
                step: Step::Waiting,
                link: None,
                after_sign_in: false,
                handle: None,
                run: 0,
            },
            ops,
            _run: None,
        };
        this.run(cx);
        this
    }

    /// Try again after it failed.
    pub fn again(&mut self, cx: &mut Context<Self>) {
        if !self.approving.running() {
            self.run(cx);
        }
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        self.approving.step = Step::Waiting;
        self.approving.link = None;
        match (self.ops.start)(self.approving.account.clone()) {
            Err(error) => self.approving.step = Step::Failed(error),
            Ok((handle, mut events)) => {
                self.approving.handle = handle;
                self._run = Some(cx.spawn(async move |this, cx| {
                    while let Some(event) = events.next().await {
                        let Ok(saving) = this.update(cx, |this, cx| this.on_event(event, cx)) else {
                            return;
                        };
                        let Some(saving) = saving else { continue };
                        let saved = saving.await;
                        this.update(cx, |this, cx| this.on_saved(saved, cx)).ok();
                        return;
                    }
                }));
            }
        }
        cx.notify();
    }

    /// What the approval said; the save that follows once it is approved.
    fn on_event(
        &mut self,
        event: Event,
        cx: &mut Context<Self>,
    ) -> Option<LocalBoxFuture<'static, Result<CloudAccount, String>>> {
        cx.notify();
        match event {
            Event::Link(link) => self.approving.link = Some(link),
            Event::Ended(end) => {
                self.approving.handle = None;
                self.approving.step = Step::Failed(failure(&end));
            }
            Event::Approved(token) => {
                self.approving.handle = None;
                self.approving.step = Step::Saving;
                let (account, email) = (self.approving.account.clone(), self.approving.email.clone());
                return Some((self.ops.save)(account, email.unwrap_or_default(), token));
            }
        }
        None
    }

    fn on_saved(&mut self, saved: Result<CloudAccount, String>, cx: &mut Context<Self>) {
        match saved {
            Ok(account) => {
                CloudAccountSaved::publish(account.clone(), cx);
                cx.emit(Approved(account));
            }
            Err(error) => self.approving.step = Step::Failed(error),
        }
        cx.notify();
    }
}

impl Plans {
    /// Whether this build runs the cloud machines.
    pub fn cloud_here(&self) -> bool {
        (self.backend.cloud.available)()
    }

    /// Whether a Claude login can be offered for Cloud: signed in, while cloud machines run here.
    pub fn offers_cloud(&self, plan: &PlanUsage) -> bool {
        plan.agent == SessionAgent::Claude && plan.signed_in && self.cloud_here()
    }

    /// Whether the login has a cloud approval saved.
    pub fn works_on_cloud(&self, plan: &PlanUsage) -> bool {
        plan.agent == SessionAgent::Claude && self.cloud.ready.contains(&super::fold_key(plan))
    }

    /// Read again which Claude logins work on Cloud.
    pub fn read_cloud(&mut self, cx: &mut Context<Self>) {
        let Load::Ready(list) = &self.plans else { return };
        if !(self.backend.cloud.available)() {
            return;
        }
        let accounts: Vec<Option<String>> = list
            .iter()
            .filter(|plan| plan.agent == SessionAgent::Claude && plan.signed_in)
            .map(|plan| plan.account.clone())
            .collect();
        let reading = (self.backend.cloud.ready)(accounts);
        cx.spawn(async move |this, cx| {
            let ready = reading.await;
            this.update(cx, |page, cx| {
                page.cloud.ready = ready
                    .into_iter()
                    .map(|account| login_key(SessionAgent::Claude, account.as_deref()))
                    .collect();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A Claude login just signed in: go on to its cloud approval, unless it already has one or no cloud runs here.
    pub(super) fn after_sign_in(&mut self, plan: &PlanUsage, cx: &mut Context<Self>) {
        if self.offers_cloud(plan) && !self.works_on_cloud(plan) {
            self.allow_on_cloud(plan, true, cx);
        }
    }

    /// Start the cloud approval of a Claude login: "Allow on Cloud", or right after its sign-in.
    pub fn allow_on_cloud(&mut self, plan: &PlanUsage, after_sign_in: bool, cx: &mut Context<Self>) {
        if !self.offers_cloud(plan) || self.cloud.approving.as_ref().is_some_and(Approving::running) {
            return;
        }
        self.cloud.seq += 1;
        let run = self.cloud.seq;
        self.cloud.note = None;
        let mut approving = Approving {
            account: plan.account.clone(),
            email: plan.email.clone(),
            step: Step::Waiting,
            link: None,
            after_sign_in,
            handle: None,
            run,
        };
        match (self.backend.cloud.start)(plan.account.clone()) {
            Err(error) => approving.step = Step::Failed(error),
            Ok((handle, mut events)) => {
                approving.handle = handle;
                cx.spawn(async move |this, cx| {
                    while let Some(event) = events.next().await {
                        if this.update(cx, |page, cx| page.on_approval(run, event, cx)).is_err() {
                            return;
                        }
                    }
                })
                .detach();
            }
        }
        self.cloud.approving = Some(approving);
        cx.notify();
    }

    fn on_approval(&mut self, run: u64, event: Event, cx: &mut Context<Self>) {
        let Some(approving) = self.cloud.approving.as_mut().filter(|each| each.run == run) else {
            return;
        };
        match event {
            Event::Link(link) => approving.link = Some(link),
            Event::Ended(end) => {
                approving.handle = None;
                if end != End::Cancelled {
                    approving.step = Step::Failed(failure(&end));
                }
            }
            Event::Approved(token) => {
                approving.handle = None;
                approving.step = Step::Saving;
                let (account, email) = (approving.account.clone(), approving.email.clone());
                let saving = (self.backend.cloud.save)(account, email.unwrap_or_default(), token);
                cx.spawn(async move |this, cx| {
                    let saved = saving.await;
                    this.update(cx, |page, cx| page.on_saved(run, saved, cx)).ok();
                })
                .detach();
            }
        }
        cx.notify();
    }

    fn on_saved(&mut self, run: u64, saved: Result<CloudAccount, String>, cx: &mut Context<Self>) {
        // New session starts on it at once, even when this card closed meanwhile.
        if let Ok(account) = &saved {
            CloudAccountSaved::publish(account.clone(), cx);
        }
        let Some(approving) = self.cloud.approving.as_mut().filter(|each| each.run == run) else {
            return;
        };
        match saved {
            Ok(_) => {
                let key = approving.key();
                let name = approving.email.clone().unwrap_or_else(|| "This Claude account".into());
                self.cloud.approving = None;
                self.cloud.ready.insert(key);
                self.cloud.note = Some(allowed_note(&name));
            }
            Err(error) => approving.step = Step::Failed(error),
        }
        cx.notify();
    }

    /// "Not now", Cancel or Close: the approval stops, and the account stays without cloud.
    pub fn close_approval(&mut self, cx: &mut Context<Self>) {
        // Dropping the handle cancels `claude setup-token`.
        self.cloud.approving = None;
        cx.notify();
    }

    /// Try again after a failed approval.
    pub fn approve_again(&mut self, cx: &mut Context<Self>) {
        let Some(approving) = self.cloud.approving.as_ref().filter(|each| !each.running()) else {
            return;
        };
        let (account, after) = (approving.account.clone(), approving.after_sign_in);
        let plan = match &self.plans {
            Load::Ready(list) => list
                .iter()
                .find(|plan| plan.agent == SessionAgent::Claude && plan.account == account)
                .cloned(),
            _ => None,
        };
        if let Some(plan) = plan {
            self.allow_on_cloud(&plan, after, cx);
        }
    }

    /// The account at `key` left this computer: its approval goes too, so no token stays that no row can remove.
    /// Whether it had one.
    pub(super) fn forget_cloud(&mut self, key: &str, account: Option<String>, cx: &mut Context<Self>) -> bool {
        if !self.cloud.ready.remove(key) {
            return false;
        }
        let forgetting = (self.backend.cloud.forget)(account);
        cx.spawn(async move |this, cx| {
            let done = forgetting.await;
            this.update(cx, |page, cx| {
                match done {
                    Ok(account) => publish(account, cx),
                    Err(error) => page.problem = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        true
    }

    /// "Remove from Cloud": cloud sessions stop using this account; machines lose it at their next connect.
    pub fn remove_from_cloud(&mut self, plan: &PlanUsage, cx: &mut Context<Self>) {
        let key = super::fold_key(plan);
        let name = login_name(plan);
        let forgetting = (self.backend.cloud.forget)(plan.account.clone());
        cx.spawn(async move |this, cx| {
            let done = forgetting.await;
            this.update(cx, |page, cx| {
                match done {
                    Ok(account) => {
                        publish(account, cx);
                        page.cloud.ready.remove(&key);
                        page.cloud.note = Some(format!("{name} no longer runs cloud sessions."));
                    }
                    Err(error) => page.problem = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
