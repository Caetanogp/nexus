//! The Code sessions' runner starts on the background executor, so a window draws its first frame while the store
//! opens. The open takes the store's SQLite write lock. When another Nexus process holds that lock, the open waits up
//! to the store's busy timeout. Until the start ends, each window is read-only ([`crate::owner::Owner::Opening`]).
//! Then every window adopts the runner, or records why the start was refused.

use std::rc::Rc;
#[cfg(test)]
use std::sync::Arc;

use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use gpui_kit::*;
use nexus_workbench::provider::LocalProvidersOptIn;

use super::{Shell, dispatch, windows};
use crate::code_run::{CodeEvent, CodeRunner};
use crate::owner::Refused;

/// What [`super::runner`] gives a window: the runner this build holds, or a start still in progress.
pub enum Runner {
    Ready(Rc<CodeRunner>),
    /// The runner starts on the background executor. Each window adopts it when it is ready
    /// (`Workspace::adopt_runner`), or gets the refusal (`Workspace::runner_refused`).
    Opening,
}

type Started = Result<(CodeRunner, UnboundedReceiver<CodeEvent>), Refused>;
#[cfg(test)]
type Start = Arc<dyn Fn(&str, &str, crate::backend::SessionClient, LocalProvidersOptIn) -> Started + Send + Sync>;

/// A test's start in place of [`CodeRunner::start`] (see [`test_start`]).
#[cfg(test)]
struct StartWith(Start);

#[cfg(test)]
impl Global for StartWith {}

/// Start the runner on the background executor, unless a start is in progress already.
pub(super) fn begin(
    gateway: &str,
    scope: &str,
    client: crate::backend::SessionClient,
    local_providers_opt_in: LocalProvidersOptIn,
    cx: &mut App,
) {
    if std::mem::replace(&mut cx.global_mut::<Shell>().starting, true) {
        return;
    }
    #[cfg(test)]
    let start: Start = match cx.try_global::<StartWith>() {
        Some(with) => with.0.clone(),
        None => Arc::new(CodeRunner::start),
    };
    #[cfg(not(test))]
    let start = CodeRunner::start;
    let signed_in = cx.global::<Shell>().gateway.marker().is_some();
    let opt_in = local_providers_opt_in.clone();
    let (gateway, scope) = (gateway.to_owned(), scope.to_owned());
    let started = cx.background_spawn(async move { start(&gateway, &scope, client, local_providers_opt_in) });
    cx.spawn(async move |cx| {
        let started = started.await;
        cx.update(|cx| finish(started, signed_in, &opt_in, cx));
    })
    .detach();
}

/// The start ended: hand the runner to every window, or tell each window why the start was refused. `signed_in`: an
/// account was signed in when the start began.
fn finish(started: Started, signed_in: bool, opt_in: &LocalProvidersOptIn, cx: &mut App) {
    let shell = cx.global_mut::<Shell>();
    shell.starting = false;
    let quitting = shell.quitting;
    let (runner, events) = match started {
        Ok(started) => started,
        Err(refused) => {
            // Another app owns the store: bring its schema up to this build's, once, so the readers find its columns.
            if let Some(data) = crate::paths::data_dir() {
                cx.background_spawn(async move { crate::local_store::migrate(&data) })
                    .detach();
            }
            for (window, workspace) in windows(cx) {
                let refused = refused.clone();
                let _ = window.update(cx, |_, _, cx| {
                    workspace.update(cx, |workspace, cx| workspace.runner_refused(refused, cx))
                });
            }
            return;
        }
    };
    // The app quits: the runner lets go of the store at once.
    if quitting {
        runner.shutdown();
        return;
    }
    // The Gateway or the sign-in can change while the store opens. The runner takes the one in use now, and does
    // what a sign-out does to a runner (`identity_reader`, `Workspace`'s sign-out) when the account signed out.
    let gateway = cx.global::<Shell>().gateway.clone();
    runner.set_gateway(gateway.url(), gateway.session_client());
    if signed_in && gateway.marker().is_none() {
        if opt_in.enabled() {
            runner.retire_service_after_sign_out();
            runner.refresh_local_service_account();
        } else {
            runner.signed_out();
        }
    }
    let runner = Rc::new(runner);
    crate::keep_awake::runner(runner.awake_engine());
    super::sign_out::runner(runner.awake_engine());
    // The new session form asked for these before the runner was here (`open_new_code_form`).
    runner.load_agents();
    runner.load_access();
    let reader = cx.spawn(async move |cx| {
        let mut events = events;
        while let Some(first) = events.next().await {
            // A busy agent writes many events at once: each window reads the store once for all that came in.
            let mut batch = vec![first];
            while let Ok(more) = events.try_recv() {
                batch.push(more);
            }
            cx.update(|cx| dispatch(batch, cx));
        }
    });
    let shell = cx.global_mut::<Shell>();
    shell.runner = Some(runner.clone());
    shell._code_events = Some(reader);
    for (window, workspace) in windows(cx) {
        let runner = runner.clone();
        let _ = window.update(cx, |_, window, cx| {
            workspace.update(cx, |workspace, cx| workspace.adopt_runner(runner, window, cx))
        });
    }
}

/// Whether the runner's start is in progress on the background executor.
pub fn starting(cx: &App) -> bool {
    cx.try_global::<Shell>().is_some_and(|shell| shell.starting)
}

/// Make the runner's background start call `start` in place of [`CodeRunner::start`], for a test.
#[cfg(test)]
pub(crate) fn test_start(
    start: impl Fn(&str, &str, crate::backend::SessionClient, LocalProvidersOptIn) -> Started + Send + Sync + 'static,
    cx: &mut App,
) {
    cx.set_global(StartWith(Arc::new(start)));
}
