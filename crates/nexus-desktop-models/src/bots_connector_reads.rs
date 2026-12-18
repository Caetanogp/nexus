//! What the trigger form reads through the organization's connectors: the Slack channels a Slack trigger can watch,
//! and the Linear teams a Linear trigger can watch. Each is read once per organization, page by page, with the window's
//! account ([`super::BotsGateway`]). A direct message is no channel, so it is dropped. [`BotsEvent::Connectors`] says a
//! read finished.

use std::rc::Rc;

use gpui_kit::Context;
use nexus_client::connector_reads::{
    LINEAR_TEAMS_PAGE, LINEAR_TEAMS_READ, LinearTeam, LinearTeamsRequest, SLACK_CHANNELS_PAGE, SLACK_CHANNELS_READ,
    SlackChannel, SlackChannelsRequest, read_linear_teams, read_slack_channels,
};
use nexus_desktop_services::gateway_call::Verb;
use serde_json::Value;

use super::{Bots, BotsEvent, BotsGateway, Call, Load};

/// The most pages one read follows: 20 pages of 200 channels, or of 50 teams.
const MAX_PAGES: usize = 20;

impl Bots {
    /// The Slack channels Nexus's Slack connector sees ([`Bots::load_slack_channels`]).
    pub fn slack_channels(&self) -> &Load<Vec<SlackChannel>> {
        &self.slack_channels
    }

    /// Read the Slack channels, unless they were read or are being read. A failed read reads again.
    pub fn load_slack_channels(&mut self, cx: &mut Context<Self>) {
        if matches!(self.slack_channels, Load::Loading | Load::Ready(_)) {
            return;
        }
        let Some(gateway) = self.gateway.clone() else {
            return;
        };
        self.slack_channels = Load::Loading;
        let read = pages(
            gateway,
            SLACK_CHANNELS_READ,
            |after| {
                let body = SlackChannelsRequest {
                    limit: Some(SLACK_CHANNELS_PAGE),
                    after,
                };
                serde_json::to_value(body).ok()
            },
            |answer| {
                let page = read_slack_channels(answer);
                let channels = page.channels.into_iter().filter(SlackChannel::is_channel).collect();
                (channels, page.next)
            },
        );
        self.read_connector(Call::SlackChannels, read, |this| &mut this.slack_channels, cx);
    }

    /// The Linear teams Nexus's Linear connector sees ([`Bots::load_linear_teams`]).
    pub fn linear_teams(&self) -> &Load<Vec<LinearTeam>> {
        &self.linear_teams
    }

    /// Read the Linear teams, unless they were read or are being read. A failed read reads again.
    pub fn load_linear_teams(&mut self, cx: &mut Context<Self>) {
        if matches!(self.linear_teams, Load::Loading | Load::Ready(_)) {
            return;
        }
        let Some(gateway) = self.gateway.clone() else {
            return;
        };
        self.linear_teams = Load::Loading;
        let read = pages(
            gateway,
            LINEAR_TEAMS_READ,
            |after| {
                let body = LinearTeamsRequest {
                    first: Some(LINEAR_TEAMS_PAGE),
                    after,
                };
                serde_json::to_value(body).ok()
            },
            |answer| {
                let page = read_linear_teams(answer);
                let teams = page.teams.into_iter().filter(|team| !team.id.is_empty()).collect();
                (teams, page.next)
            },
        );
        self.read_connector(Call::LinearTeams, read, |this| &mut this.linear_teams, cx);
    }

    /// Run `read` as `call`, and put what it gives in the slot `slot` names, for this organization only.
    fn read_connector<T: 'static>(
        &mut self,
        call: Call,
        read: impl Future<Output = Result<Vec<T>, String>> + 'static,
        slot: fn(&mut Bots) -> &mut Load<Vec<T>>,
        cx: &mut Context<Self>,
    ) {
        let org = self.org.clone();
        let task = cx.spawn(async move |this, cx| {
            let answer = read.await;
            let _ = this.update(cx, |this, cx| {
                if this.org != org {
                    return;
                }
                slot(this).finish(answer);
                cx.emit(BotsEvent::Connectors);
                cx.notify();
            });
        });
        self.calls.insert(call, task);
        cx.notify();
    }
}

/// Every page of `path`: `body` makes a page's request from the previous page's `next`, and `page` reads a page's
/// items and its `next`.
async fn pages<T>(
    gateway: Rc<dyn BotsGateway>,
    path: &'static str,
    body: impl Fn(Option<String>) -> Option<Value>,
    page: impl Fn(&Value) -> (Vec<T>, Option<String>),
) -> Result<Vec<T>, String> {
    let mut items = Vec::new();
    let mut after = None;
    for _ in 0..MAX_PAGES {
        let answer = gateway
            .write_keyed(
                Verb::Post,
                path.into(),
                body(after.take()),
                uuid::Uuid::new_v4().to_string(),
            )
            .await
            .map_err(|error| error.to_string())?;
        let (more, next) = page(&answer);
        items.extend(more);
        match next.filter(|next| !next.is_empty()) {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    Ok(items)
}
