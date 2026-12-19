use super::Identity;

pub(super) struct Owner<'a> {
    pub(super) identity: &'a Identity,
    pub(super) scope: &'a str,
    pub(super) current: bool,
}

pub(super) struct AccountRead<'a> {
    pub(super) identity: &'a Identity,
    pub(super) scope: &'a str,
    pub(super) same_runner: bool,
}

pub(super) enum Event<'a> {
    AccountRead(Option<AccountRead<'a>>),
    CredentialsChanged,
    IdentityChanged(Option<&'a Identity>),
    ScopeChanged(&'a str),
    WindowClosed { main_windows_left: bool },
    Teardown,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Change {
    Keep,
    Replace,
    Withdraw,
}

pub(super) fn transition(owner: Option<Owner<'_>>, event: Event<'_>) -> Change {
    use Change::{Keep, Replace, Withdraw};
    let withdraw = match event {
        Event::AccountRead(None) => return Keep,
        Event::AccountRead(Some(read)) => {
            return if owner.is_some_and(|owner| {
                read.same_runner && owner.current && owner.identity == read.identity && owner.scope == read.scope
            }) {
                Keep
            } else {
                Replace
            };
        }
        Event::CredentialsChanged => owner.is_some_and(|owner| !owner.current),
        Event::IdentityChanged(identity) => {
            owner.is_some_and(|owner| !owner.current || Some(owner.identity) != identity)
        }
        Event::ScopeChanged(scope) => owner.is_some_and(|owner| owner.scope != scope),
        Event::WindowClosed { main_windows_left } => owner.is_some() && !main_windows_left,
        Event::Teardown => owner.is_some(),
    };
    if withdraw { Withdraw } else { Keep }
}

#[cfg(test)]
mod tests;
