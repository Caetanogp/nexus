//! The app holds one ACP proposal surface for the accepted account and runner scope.

use std::{rc::Rc, sync::Arc};

use futures::{StreamExt as _, channel::mpsc, stream};
use gpui_kit::{App, AppContext as _, Entity, EntityId, Global, Task, WindowId};
use uuid::Uuid;

use super::{Shell, retention::Identity};
use crate::backend::{Backend, ExecutionAuthority};
use crate::code_run::{AcpProposalSurface, CodeRunner};
use crate::gateway::Account;
use crate::workspace::acp_review::{self as view, ReviewCard};
use crate::workspace::gateway_access::{AccountGateway, account_for_read};

mod card;
mod lifecycle;
mod state;

pub(crate) use card::CardContent;
use lifecycle::{AccountRead, Change, Event, Owner, transition};
pub(crate) use state::Decision;
use state::Pending;

struct Presentation {
    window: WindowId,
    entity: Entity<ReviewCard>,
}

enum Message {
    Changed,
    Answer(Uuid, Decision),
}

impl Message {
    fn answer_for(self, current: Uuid) -> Option<Decision> {
        if let Self::Answer(id, decision) = self
            && id == current
        {
            Some(decision)
        } else {
            None
        }
    }
}

struct ReviewHost {
    runner: Rc<CodeRunner>,
    account: AccountGateway,
    identity: Identity,
    scope: String,
    id: Uuid,
    surface: Rc<AcpProposalSurface>,
    answers: mpsc::UnboundedSender<Message>,
    pending: Option<(Uuid, CardContent)>,
    presentation: Option<Presentation>,
    _reader: Task<()>,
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
    scope: &str,
    account: &Account,
    execution: &ExecutionAuthority,
    sign_in: AccountGateway,
    cx: &mut App,
) {
    let gateway = sign_in.url().to_owned();
    let Some(identity) = sign_in
        .marker()
        .and_then(|marker| Identity::at(&gateway, marker, account))
    else {
        return;
    };
    let host = cx.try_global::<ReviewHost>();
    let read = AccountRead {
        identity: &identity,
        scope,
        same_runner: host.is_some_and(|host| Rc::ptr_eq(&host.runner, runner)),
    };
    if transition(host.map(ReviewHost::owner), Event::AccountRead(Some(read))) == Change::Keep {
        runner.set_acp_proposal_account(account, &gateway, Some((execution.clone(), sign_in)));
        route_changed(cx);
        return;
    }
    withdraw(cx);
    let Some((surface, changes)) = runner.install_acp_proposal_review() else {
        return;
    };
    let surface = Rc::new(surface);
    let id = Uuid::new_v4();
    let (answers, replies) = mpsc::unbounded();
    let reader = listen(id, surface.clone(), changes, replies, cx);
    cx.set_global(ReviewHost {
        runner: runner.clone(),
        account: sign_in.clone(),
        identity,
        scope: scope.to_owned(),
        id,
        surface,
        answers,
        pending: None,
        presentation: None,
        _reader: reader,
    });
    runner.set_acp_proposal_account(account, &gateway, Some((execution.clone(), sign_in)));
}

fn apply(event: Event<'_>, cx: &mut App) {
    if transition(cx.try_global::<ReviewHost>().map(ReviewHost::owner), event) != Change::Withdraw {
        return;
    }
    let host = cx.remove_global::<ReviewHost>();
    host.surface.deactivate();
    host.runner.clear_acp_proposal_account();
    if let Some(shown) = host.presentation {
        refresh(shown.window, cx);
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
    route_changed(cx);
}

fn listen(
    id: Uuid,
    surface: Rc<AcpProposalSurface>,
    changes: mpsc::Receiver<()>,
    replies: mpsc::UnboundedReceiver<Message>,
    cx: &mut App,
) -> Task<()> {
    cx.spawn(async move |cx| {
        let mut pending = None;
        let mut events = stream::select(changes.map(|()| Message::Changed), replies);
        let mut request_id = Uuid::new_v4();
        while let Some(event) = events.next().await {
            pending = match event {
                Message::Changed => Pending::load(&*surface).await,
                answer => {
                    let Some(decision) = answer.answer_for(request_id) else {
                        continue;
                    };
                    let Some(review) = pending.take() else { continue };
                    review.answer(&*surface, decision).await
                }
            };
            request_id = Uuid::new_v4();
            cx.update(|cx| {
                if cx
                    .try_global::<ReviewHost>()
                    .is_some_and(|host| host.id == id && host.account.current())
                {
                    let host = cx.global_mut::<ReviewHost>();
                    host.pending = pending
                        .as_ref()
                        .map(|pending| (request_id, CardContent::new(request_id, pending)));
                    if let Some(shown) = host.presentation.take() {
                        refresh(shown.window, cx);
                    }
                    route_changed(cx);
                }
            });
        }
    })
}

pub(crate) fn route_changed(cx: &mut App) {
    if cx.try_global::<ReviewHost>().is_some_and(|host| host.pending.is_some()) {
        cx.defer(route);
    }
}

fn route(cx: &mut App) {
    let Some(host) = cx.try_global::<ReviewHost>() else {
        return;
    };
    let Some((id, content)) = host.pending.as_ref().filter(|_| host.account.current()) else {
        return;
    };
    let target = target_window(&host.identity, content.origin.as_deref(), cx);
    if host.presentation.as_ref().map(|shown| shown.window) == target.as_ref().map(|open| open.0) {
        return;
    }
    let id = *id;
    let content = content.clone();
    if let Some(shown) = cx.global_mut::<ReviewHost>().presentation.take() {
        refresh(shown.window, cx);
    }
    if let Some((window, workspace)) = target {
        let input = view::input(workspace.read(cx));
        let entity = cx.new(|cx| ReviewCard::new(id, content, input, cx));
        cx.global_mut::<ReviewHost>().presentation = Some(Presentation { window, entity });
        refresh(window, cx);
    }
}

fn target_window(
    identity: &Identity,
    origin: Option<&str>,
    cx: &App,
) -> Option<(WindowId, Entity<crate::workspace::Workspace>)> {
    let shell = cx.global::<Shell>();
    let open = |id| shell.windows.iter().find(|open| open.window.window_id() == id);
    let id = shell.order.target_matching(
        |id| {
            origin.is_some_and(|session| {
                open(id).is_some_and(|open| view::session(open.workspace.read(cx)) == Some(session))
            })
        },
        |id| open(id).is_some_and(|open| view::identity(open.workspace.read(cx), cx).as_ref() == Some(identity)),
    )?;
    Some((id, open(id)?.workspace.clone()))
}

fn refresh(window: WindowId, cx: &mut App) {
    if let Some(workspace) = cx
        .global::<Shell>()
        .windows
        .iter()
        .find(|open| open.window.window_id() == window)
        .map(|open| open.workspace.clone())
    {
        cx.defer(move |cx| workspace.update(cx, |_, cx| cx.notify()));
    }
}

pub(crate) fn card(window: WindowId, cx: &App) -> Option<(Entity<ReviewCard>, &CardContent)> {
    let host = cx.try_global::<ReviewHost>().filter(|host| host.account.current())?;
    let shown = host.presentation.as_ref()?;
    let (_, content) = host.pending.as_ref()?;
    (shown.window == window).then(|| (shown.entity.clone(), content))
}

fn matches_presentation<W: Eq, E: Eq>(current: (Uuid, W, E), sent: (Uuid, W, E)) -> bool {
    current == sent
}

pub(crate) fn answer(id: Uuid, entity: EntityId, window: WindowId, decision: Decision, cx: &App) -> bool {
    let Some(host) = cx.try_global::<ReviewHost>().filter(|host| host.account.current()) else {
        return false;
    };
    let Some((current, _)) = &host.pending else {
        return false;
    };
    let Some(shown) = &host.presentation else { return false };
    matches_presentation((*current, shown.window, shown.entity.entity_id()), (id, window, entity))
        && host.answers.unbounded_send(Message::Answer(id, decision)).is_ok()
}

#[test]
fn stale_or_misdirected_answers_cannot_reach_the_pending_proposal() {
    let old = Uuid::new_v4();
    let current = Uuid::new_v4();
    assert!(matches_presentation((current, 1, 2), (current, 1, 2)));
    for wrong in [(old, 1, 2), (current, 3, 2), (current, 1, 3)] {
        assert!(!matches_presentation((current, 1, 2), wrong));
    }
    assert!(Message::Answer(old, Decision::Approve).answer_for(current).is_none());
    assert!(matches!(
        Message::Answer(current, Decision::Decline).answer_for(current),
        Some(Decision::Decline)
    ));
}
