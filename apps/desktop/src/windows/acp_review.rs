//! The app holds one ACP proposal surface for the accepted account and runner scope.

use std::{rc::Rc, sync::Arc};

use futures::channel::mpsc;
use gpui_kit::{App, Global};

use super::{Shell, retention::Identity};
use crate::backend::{Backend, ExecutionAuthority};
use crate::code_run::{AcpProposalSurface, CodeRunner};
use crate::gateway::Account;
use crate::workspace::gateway_access::{AccountGateway, account_for_read};

mod lifecycle;
use lifecycle::{AccountRead, Change, Event, Owner, transition};

struct ReviewHost {
    runner: Rc<CodeRunner>,
    account: AccountGateway,
    identity: Identity,
    scope: String,
    _surface: AcpProposalSurface,
    _changes: mpsc::Receiver<()>,
}

impl Global for ReviewHost {}

impl ReviewHost {
    fn owner(&self) -> Owner<'_> {
        Owner {
            identity: &self.identity,
            scope: &self.scope,
            current: self.account.current(),
        }
    }
}

pub(crate) fn canonical_account(gateway: &str, execution: &ExecutionAuthority, cx: &App) -> Option<AccountGateway> {
    let shell = cx.try_global::<Shell>()?;
    select_account(
        &shell.gateway,
        gateway,
        !shell.windows.is_empty(),
        shell.quitting,
        execution,
    )
}

fn select_account(
    backend: &Arc<dyn Backend>,
    gateway: &str,
    main_open: bool,
    quitting: bool,
    execution: &ExecutionAuthority,
) -> Option<AccountGateway> {
    if quitting || !main_open || backend.url() != gateway {
        return None;
    }
    account_for_read(backend, execution)
}

pub(crate) fn account_read(
    runner: &Rc<CodeRunner>,
    gateway: &str,
    scope: &str,
    account: &Account,
    execution: &ExecutionAuthority,
    cx: &mut App,
) {
    let accepted = canonical_account(gateway, execution, cx).and_then(|sign_in| {
        let identity = Identity::at(gateway, sign_in.marker()?, account)?;
        Some((sign_in, identity))
    });
    let host = cx.try_global::<ReviewHost>();
    let read = accepted.as_ref().map(|(_, identity)| AccountRead {
        identity,
        scope,
        same_runner: host.is_some_and(|host| Rc::ptr_eq(&host.runner, runner)),
    });
    if transition(host.map(ReviewHost::owner), Event::AccountRead(read)) != Change::Replace {
        return;
    }
    let Some((sign_in, identity)) = accepted else { return };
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

fn apply(event: Event<'_>, cx: &mut App) {
    if transition(cx.try_global::<ReviewHost>().map(ReviewHost::owner), event) == Change::Withdraw {
        drop(cx.remove_global::<ReviewHost>());
    }
}

pub(super) fn withdraw(cx: &mut App) {
    apply(Event::Teardown, cx);
}

pub(super) fn revoke_stale(cx: &mut App) {
    apply(Event::CredentialsChanged, cx);
}

pub(super) fn identity_changed(identity: Option<&Identity>, cx: &mut App) {
    apply(Event::IdentityChanged(identity), cx);
}

pub(crate) fn set_runner_scope(runner: &CodeRunner, scope: &str, cx: &mut App) {
    apply(Event::ScopeChanged(scope), cx);
    runner.set_scope(scope);
}

pub(super) fn window_closed(cx: &mut App) {
    apply(
        Event::WindowClosed {
            main_windows_left: super::front(cx).is_some(),
        },
        cx,
    );
}
