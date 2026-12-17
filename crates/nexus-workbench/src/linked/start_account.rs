use crate::Workbench;
use crate::accounts::{self, launch::LaunchLock};
use crate::event::{SessionAgent, Via};
use crate::harness::harness;
use crate::store::ThreadRecord;

use super::{OrchCode, OrchError, refuse};

pub(crate) fn check_support(agent: SessionAgent) -> Result<(), OrchError> {
    if harness(agent).accounts().is_none() {
        return refuse(
            OrchCode::AccountSelectionUnsupported,
            format!("{} does not support account selection.", harness(agent).label()),
        );
    }
    Ok(())
}

pub(crate) fn route_refusal(route: &str) -> OrchError {
    OrchError::new(
        OrchCode::AccountRouteUnsupported,
        format!("{route} does not support account selection."),
    )
}

/// Claude can rotate when the agent starts, after the initial reply.
pub(super) fn reported(record: &ThreadRecord, pinned: bool) -> Option<String> {
    let folders = Workbench::plan_accounts(&record.summary)?;
    (pinned || record.native_started || !folders.moves_running_session)
        .then(|| accounts::public_id(record.summary.account.as_deref()))
}

fn parse(selector: &str) -> Option<Option<String>> {
    if selector == accounts::OWN {
        Some(None)
    } else {
        accounts::valid_id(selector).then(|| Some(selector.to_owned()))
    }
}

fn unavailable(agent: SessionAgent) -> OrchError {
    OrchError::new(
        OrchCode::AccountUnavailable,
        format!(
            "That {} account is unavailable on this computer.",
            harness(agent).label()
        ),
    )
}

impl Workbench {
    pub(crate) fn select_start_account(
        &self,
        agent: SessionAgent,
        via: Via,
        selector: &str,
    ) -> Result<Option<String>, OrchError> {
        check_support(agent)?;
        if via != Via::Subscription {
            return Err(route_refusal("The Nexus Gateway route"));
        }
        let account = parse(selector).ok_or_else(|| unavailable(agent))?;
        self.check_start_account(agent, &account)?;
        Ok(account)
    }

    fn check_start_account(&self, agent: SessionAgent, account: &Option<String>) -> Result<(), OrchError> {
        if let Some(id) = account {
            let dir = self.account_dir(agent, id).map_err(|_| unavailable(agent))?;
            if accounts::missing_login(agent, &dir) {
                return Err(unavailable(agent));
            }
        }
        let signed_out = self
            .rotation_of(agent)
            .is_some_and(|rotation| rotation.seen.get(account).is_some_and(|seen| seen.signed_out));
        if signed_out || self.account_known_signed_out(agent, account) {
            return Err(unavailable(agent));
        }
        Ok(())
    }

    pub(super) fn reserve_start_account(
        &self,
        agent: SessionAgent,
        via: Via,
        selector: &str,
    ) -> Result<(Option<String>, Option<LaunchLock>), OrchError> {
        let account = self.select_start_account(agent, via, selector)?;
        let lock = account
            .as_deref()
            .map(|id| self.hold_start_account(agent, id))
            .transpose()?;
        // A removal could have completed before the shared lock was acquired.
        self.check_start_account(agent, &account)?;
        Ok((account, lock))
    }

    pub(crate) fn hold_start_account(&self, agent: SessionAgent, id: &str) -> Result<LaunchLock, OrchError> {
        self.accounts_root()
            .and_then(|root| accounts::launch::hold(&root, agent, id))
            .map_err(|_| unavailable(agent))
    }

    pub(crate) fn retry_start_account(
        &self,
        existing: &ThreadRecord,
        agent: SessionAgent,
        selector: Option<&str>,
    ) -> Result<Option<String>, OrchError> {
        let pinned = self.reader().account_is_pinned(&existing.summary.id)?;
        if let Some(selector) = selector
            && (!pinned
                || existing.summary.agent != agent
                || parse(selector).as_ref() != Some(&existing.summary.account))
        {
            return refuse(
                OrchCode::BadInput,
                "That key already names a session with a different account selection.",
            );
        }
        Ok(reported(existing, pinned))
    }
}
