//! The app owns one local ACP proposal surface and presents it in a single main window.

use std::rc::Rc;

use futures::{FutureExt as _, StreamExt as _, channel::mpsc, stream};
use gpui_kit::*;
use uuid::Uuid;

use super::{Shell, front, retention::Identity};
use crate::backend::ExecutionAuthority;
use crate::code_run::CodeRunner;
use crate::gateway::Account;
use crate::workspace::acp_review::{
    AcpReviewDialog, ReviewDecision, ReviewDetails, ReviewError, ReviewSubmission, app_shortcut,
};
use crate::workspace::gateway_access::{AccountGateway, account_for_read};

mod source;
use source::{PendingReview, load_review};

type Submit = Box<dyn Fn(ReviewSubmission, &mut Window, &mut App) -> Task<Result<(), ReviewError>>>;

struct ReviewHost {
    runner: Rc<CodeRunner>,
    owner: Option<Owner>,
    generation: Uuid,
    deactivate: Box<dyn Fn()>,
    deciding: Option<Uuid>,
    deferred_refresh: bool,
    refresh: mpsc::Sender<()>,
    _reader: Task<()>,
}

impl Global for ReviewHost {}

struct Owner {
    identity: Identity,
    sign_in: AccountGateway,
    authority: ExecutionAuthority,
    scope: String,
    org_id: Option<String>,
    personal: bool,
}

struct Presentation {
    authority: ExecutionAuthority,
    window: AnyWindowHandle,
    id: Uuid,
    dialog: Entity<AcpReviewDialog>,
}

impl Global for Presentation {}

impl Presentation {
    fn is_in(&self, window: WindowId) -> bool {
        self.window.window_id() == window
    }
}

pub(crate) fn accepted_account(gateway: &str, execution: &ExecutionAuthority, cx: &App) -> Option<AccountGateway> {
    let shell = cx
        .try_global::<Shell>()
        .filter(|shell| !shell.quitting && shell.gateway.url() == gateway)?;
    account_for_read(&shell.gateway, execution)
}

/// Called only after an account read has passed the Workspace's auth and scope checks.
pub(crate) fn account(
    runner: &Rc<CodeRunner>,
    account: &Account,
    sign_in: AccountGateway,
    identity: Identity,
    execution: ExecutionAuthority,
    cx: &mut App,
) {
    let gateway = sign_in.url();
    if let Some(host) = cx.try_global::<ReviewHost>() {
        if Rc::ptr_eq(&host.runner, runner) {
            if host.owner.as_ref().is_some_and(|owner| {
                owner.authority.current()
                    && owner.identity == identity
                    && owner.sign_in.current()
                    && owner.sign_in.same_sign_in(&sign_in)
                    && owner.personal == account.personal
                    && owner.org_id == account.org_id
            }) {
                if !cx.has_global::<Presentation>() {
                    refresh(cx);
                }
                return;
            }
            revoke(cx);
        } else {
            withdraw(cx);
        }
    }
    if !cx.has_global::<ReviewHost>() {
        let Some((surface, changes)) = runner.install_acp_proposal_review() else {
            return;
        };
        let surface = Rc::new(surface);
        let reader = surface.clone();
        install(
            runner.clone(),
            changes,
            move || load_review(reader.clone()),
            target_window,
            move || surface.deactivate(),
            cx,
        );
    }
    runner.set_acp_proposal_account(account, gateway, Some((execution.clone(), sign_in.clone())));
    let scope = format!("{gateway}|{}", account.org);
    cx.global_mut::<ReviewHost>().owner = Some(Owner {
        identity,
        sign_in,
        authority: execution,
        scope,
        org_id: account.org_id.clone(),
        personal: account.personal,
    });
}

/// Revoke before dropping a presentation. This also fences a pending adapter completion.
pub(super) fn revoke(cx: &mut App) {
    let Some(host) = cx.try_global::<ReviewHost>() else {
        return;
    };
    host.runner.clear_acp_proposal_account();
    let host = cx.global_mut::<ReviewHost>();
    host.owner = None;
    host.generation = Uuid::new_v4();
    clear(cx);
}

pub(super) fn revoke_stale(cx: &mut App) {
    if cx
        .try_global::<ReviewHost>()
        .and_then(|host| host.owner.as_ref())
        .is_some_and(|owner| !owner.authority.current())
    {
        revoke(cx);
    }
}

pub(super) fn withdraw(cx: &mut App) {
    revoke(cx);
    detach(cx);
}

fn detach(cx: &mut App) {
    clear(cx);
    if cx.has_global::<ReviewHost>() {
        let host = cx.remove_global::<ReviewHost>();
        (host.deactivate)();
    }
}

pub(super) fn window_closed(id: WindowId, cx: &mut App) {
    if front(cx).is_none() {
        detach(cx);
    } else if cx.try_global::<Presentation>().is_some_and(|shown| shown.is_in(id)) {
        clear(cx);
        if cx.has_global::<ReviewHost>() {
            cx.global_mut::<ReviewHost>().generation = Uuid::new_v4();
            refresh(cx);
        }
    }
}

fn refresh(cx: &mut App) {
    if cx.has_global::<ReviewHost>()
        && let Err(error) = cx.global_mut::<ReviewHost>().refresh.try_send(())
        && !error.is_full()
    {
        log::debug!("ACP review notification receiver closed");
    }
}

pub(crate) fn scope_changed(scope: &str, cx: &mut App) {
    if cx
        .try_global::<ReviewHost>()
        .and_then(|host| host.owner.as_ref())
        .is_some_and(|owner| owner.scope != scope)
    {
        revoke(cx);
    }
}

fn clear(cx: &mut App) {
    if !cx.has_global::<Presentation>() {
        return;
    }
    let shown = cx.remove_global::<Presentation>();
    cx.defer(move |cx| {
        if shown
            .window
            .update(cx, |_, window, cx| {
                shown
                    .dialog
                    .update(cx, |dialog, cx| dialog.invalidate(shown.id, window, cx));
                window.refresh();
            })
            .is_err()
        {
            log::debug!("ACP review window closed");
        }
    });
}

pub(crate) fn dialog(window: &Window, cx: &App) -> Option<Entity<AcpReviewDialog>> {
    let shown = cx.try_global::<Presentation>()?;
    (shown.authority.current() && shown.is_in(window.window_handle().window_id())).then(|| shown.dialog.clone())
}

pub(crate) fn intercept(event: &KeystrokeEvent, window: &mut Window, cx: &mut App) -> bool {
    if !dialog(window, cx).is_some_and(|dialog| dialog.read(cx).is_open()) {
        return false;
    }
    if !app_shortcut(&event.keystroke, cx) {
        // GPUI still delivers the raw key down to the Workspace's capture handler.
        cx.stop_propagation();
    }
    true
}

pub(crate) fn capture_key(event: &KeyDownEvent, window: &mut Window, cx: &mut App) {
    if !app_shortcut(&event.keystroke, cx)
        && let Some(dialog) = dialog(window, cx).filter(|dialog| dialog.read(cx).is_open())
    {
        dialog.update(cx, |dialog, cx| dialog.key_down(event, window, cx));
    }
}

pub(crate) fn reopen(id: Uuid, window: &Window, cx: &mut App) {
    if cx.try_global::<Presentation>().is_some_and(|shown| {
        shown.id == id && shown.is_in(window.window_handle().window_id()) && shown.authority.current()
    }) {
        clear(cx);
        refresh(cx);
    }
}

fn install<F: Future<Output = Option<Result<PendingReview, ()>>> + 'static>(
    runner: Rc<CodeRunner>,
    changes: mpsc::Receiver<()>,
    load: impl Fn() -> F + 'static,
    target: fn(&Identity, &App) -> Option<AnyWindowHandle>,
    deactivate: impl Fn() + 'static,
    cx: &mut App,
) {
    let (refresh, refreshes) = mpsc::channel(0);
    let reader = cx.spawn(async move |cx| {
        let mut changes = stream::select(changes, refreshes);
        while changes.next().await.is_some() {
            while matches!(changes.next().now_or_never(), Some(Some(()))) {}
            let Some(generation) = cx.update(|cx| {
                let host = cx.global_mut::<ReviewHost>();
                host.owner.as_ref().filter(|owner| owner.authority.current())?;
                if host.deciding.is_some() {
                    host.deferred_refresh = true;
                    return None;
                }
                let generation = host.generation;
                // Reserving a review invalidates the previous generation, even if loading fails.
                clear(cx);
                Some(generation)
            }) else {
                continue;
            };
            let review = load().await;
            cx.update(|cx| {
                if cx
                    .try_global::<ReviewHost>()
                    .is_some_and(|host| host.generation == generation)
                    && let Some(review) = review
                {
                    show(review, target, cx);
                }
            });
        }
    });
    cx.set_global(ReviewHost {
        runner,
        owner: None,
        generation: Uuid::new_v4(),
        deactivate: Box::new(deactivate),
        deciding: None,
        deferred_refresh: false,
        refresh,
        _reader: reader,
    });
}

fn target_window(identity: &Identity, cx: &App) -> Option<AnyWindowHandle> {
    let matching = |open: &&super::Open| open.workspace.read(cx).can_review_acp(identity, cx);
    front(cx)
        .filter(matching)
        .or_else(|| cx.global::<Shell>().windows.iter().find(matching))
        .map(|open| open.window)
}

fn show(review: Result<PendingReview, ()>, target: fn(&Identity, &App) -> Option<AnyWindowHandle>, cx: &mut App) {
    let host = cx.global::<ReviewHost>();
    let Some(owner) = &host.owner else { return };
    if !owner.authority.current() || !owner.sign_in.current() {
        return;
    }
    let Some(window) = target(&owner.identity, cx) else {
        return;
    };
    let authority = owner.authority.clone();
    match review {
        Ok(pending) => mount(
            window,
            authority,
            pending.details,
            move |answer, window, cx| {
                let id = answer.proposal_id;
                let host = cx.global_mut::<ReviewHost>();
                if host.deciding.is_some() {
                    return Task::ready(Err(ReviewError::Stale));
                }
                host.deciding = Some(id);
                let result = (pending.submit)(answer, window, cx);
                cx.spawn(async move |cx| {
                    let result = result.await;
                    cx.update(|cx| {
                        if !cx
                            .try_global::<ReviewHost>()
                            .is_some_and(|host| host.deciding == Some(id))
                        {
                            return;
                        }
                        let host = cx.global_mut::<ReviewHost>();
                        host.deciding = None;
                        let deferred = std::mem::take(&mut host.deferred_refresh);
                        let current = cx.try_global::<Presentation>().is_some_and(|shown| shown.id == id);
                        if current && result.is_ok() {
                            clear(cx);
                        }
                        if deferred || (current && result == Err(ReviewError::Stale)) {
                            refresh(cx);
                        }
                    });
                    result
                })
            },
            cx,
        ),
        Err(()) => {
            let (id, dialog) = presentation(window, authority, cx);
            dialog.update(cx, |dialog, cx| dialog.retry_load(id, cx));
            if window.update(cx, |_, window, _| window.refresh()).is_err() {
                clear(cx);
            }
        }
    }
}

fn mount(
    target: AnyWindowHandle,
    authority: ExecutionAuthority,
    details: ReviewDetails,
    submit: impl Fn(ReviewSubmission, &mut Window, &mut App) -> Task<Result<(), ReviewError>> + 'static,
    cx: &mut App,
) {
    let (id, dialog) = presentation(target, authority, cx);
    if target
        .update(cx, |_, window, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.present(
                    id,
                    details,
                    move |answer, window, cx| {
                        if answer.decision == ReviewDecision::Dismissed {
                            return Task::ready(Ok(()));
                        }
                        if cx.try_global::<Presentation>().is_some_and(|shown| {
                            shown.authority.current()
                                && shown.id == answer.proposal_id
                                && shown.is_in(window.window_handle().window_id())
                        }) {
                            submit(answer, window, cx)
                        } else {
                            Task::ready(Err(ReviewError::Stale))
                        }
                    },
                    window,
                    cx,
                )
            });
            window.refresh();
        })
        .is_err()
    {
        clear(cx);
    }
}

fn presentation(
    target: AnyWindowHandle,
    authority: ExecutionAuthority,
    cx: &mut App,
) -> (Uuid, Entity<AcpReviewDialog>) {
    let id = Uuid::new_v4();
    let dialog = if let Some(shown) = cx.try_global::<Presentation>()
        && shown.is_in(target.window_id())
    {
        shown.dialog.clone()
    } else {
        clear(cx);
        cx.new(|cx| {
            AcpReviewDialog::new(
                |id, cx| {
                    cx.try_global::<Presentation>()
                        .is_some_and(|shown| shown.id == id && shown.authority.current())
                },
                cx,
            )
        })
    };
    cx.set_global(Presentation {
        authority,
        window: target,
        id,
        dialog: dialog.clone(),
    });
    (id, dialog)
}

#[cfg(test)]
mod tests;
