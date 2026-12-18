//! The app holds one ACP proposal surface for the accepted account and runner scope.

use std::rc::Rc;

use futures::channel::mpsc;
use gpui_kit::{App, Global};

use super::{Shell, retention::Identity};
use crate::backend::ExecutionAuthority;
use crate::code_run::{AcpProposalSurface, CodeRunner};
use crate::gateway::Account;
use crate::workspace::gateway_access::{AccountGateway, account_for_read};

struct ReviewHost {
    runner: Rc<CodeRunner>,
    account: AccountGateway,
    identity: Identity,
    scope: String,
    _surface: AcpProposalSurface,
    _changes: mpsc::Receiver<()>,
}

impl Global for ReviewHost {}

pub(crate) fn account_read(
    runner: &Rc<CodeRunner>,
    gateway: &str,
    scope: &str,
    account: &Account,
    execution: &ExecutionAuthority,
    cx: &mut App,
) {
    let Some(shell) = cx
        .try_global::<Shell>()
        .filter(|shell| !shell.quitting && !shell.windows.is_empty() && shell.gateway.url() == gateway)
    else {
        return;
    };
    let Some(sign_in) = account_for_read(&shell.gateway, execution) else {
        return;
    };
    let Some(identity) = Identity::current(shell.gateway.as_ref(), account) else {
        return;
    };
    if cx.try_global::<ReviewHost>().is_some_and(|host| {
        Rc::ptr_eq(&host.runner, runner)
            && host.scope == scope
            && host.identity == identity
            && host.account.same_sign_in(&sign_in)
    }) {
        return;
    }
    withdraw(cx);
    let Some((surface, changes)) = runner.install_acp_proposal_review() else {
        return;
    };
    // The account stays unbound until Desktop can show and resolve reviews.
    cx.set_global(ReviewHost {
        runner: runner.clone(),
        account: sign_in,
        identity,
        scope: scope.to_owned(),
        _surface: surface,
        _changes: changes,
    });
}

pub(super) fn withdraw(cx: &mut App) {
    if cx.has_global::<ReviewHost>() {
        drop(cx.remove_global::<ReviewHost>());
    }
}

pub(super) fn revoke_stale(cx: &mut App) {
    if cx
        .try_global::<ReviewHost>()
        .is_some_and(|host| !host.account.current())
    {
        withdraw(cx);
    }
}

pub(super) fn identity_changed(identity: Option<&Identity>, cx: &mut App) {
    if cx
        .try_global::<ReviewHost>()
        .is_some_and(|host| !host.account.current() || Some(&host.identity) != identity)
    {
        withdraw(cx);
    }
}

pub(crate) fn set_runner_scope(runner: &CodeRunner, scope: &str, cx: &mut App) {
    if cx.try_global::<ReviewHost>().is_some_and(|host| host.scope != scope) {
        withdraw(cx);
    }
    runner.set_scope(scope);
}

pub(super) fn window_closed(cx: &mut App) {
    if super::front(cx).is_none() {
        withdraw(cx);
    }
}
