//! What the trigger form reads through the organization's connectors: the Slack channels a Slack trigger can watch.
//! Read once per organization, page by page, with the window's account ([`super::BotsGateway`]). A direct message is
//! no channel, so it is dropped. [`BotsEvent::Connectors`] says a read finished.

use std::rc::Rc;

use gpui_kit::Context;
use nexus_client::connector_reads::{
    SLACK_CHANNELS_PAGE, SLACK_CHANNELS_READ, SlackChannel, SlackChannelsRequest, read_slack_channels,
};
use nexus_desktop_services::gateway_call::Verb;

use super::{Bots, BotsEvent, BotsGateway, Call, Load};

/// The most pages one read follows: 20 pages of 200 channels.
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
        let org = self.org.clone();
        let task = cx.spawn(async move |this, cx| {
            let answer = slack_pages(gateway).await;
            let _ = this.update(cx, |this, cx| {
                if this.org != org {
                    return;
                }
                this.slack_channels.finish(answer);
                cx.emit(BotsEvent::Connectors);
                cx.notify();
            });
        });
        self.calls.insert(Call::SlackChannels, task);
        cx.notify();
    }
}

/// Every page of the Slack channels, direct messages dropped.
async fn slack_pages(gateway: Rc<dyn BotsGateway>) -> Result<Vec<SlackChannel>, String> {
    let mut channels = Vec::new();
    let mut after = None;
    for _ in 0..MAX_PAGES {
        let body = SlackChannelsRequest {
            limit: Some(SLACK_CHANNELS_PAGE),
            after: after.take(),
        };
        let answer = gateway
            .write_keyed(
                Verb::Post,
                SLACK_CHANNELS_READ.into(),
                serde_json::to_value(&body).ok(),
                uuid::Uuid::new_v4().to_string(),
            )
            .await
            .map_err(|error| error.to_string())?;
        let page = read_slack_channels(&answer);
        channels.extend(page.channels.into_iter().filter(SlackChannel::is_channel));
        match page.next.filter(|next| !next.is_empty()) {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    Ok(channels)
}
