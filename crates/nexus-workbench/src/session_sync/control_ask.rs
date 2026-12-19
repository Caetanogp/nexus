//! The person's answers to "Allow this device to control this computer?" (`control_asks.rs` keeps them), and the
//! checks every controller passes on this computer: a grant given here, and for a browser, the organization's "Open
//! sessions in a browser".

use serde::{Deserialize, Serialize};

use super::Backend;
use super::control::{ControlAsk, Settings};
use crate::store::control_asks::BROWSER;
use crate::{Result, Workbench};

/// What the person answers about a device on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControllerAnswer {
    /// "Allow": the device may control this computer.
    Allow,
    /// "Don't allow": the device does not ask again for a day.
    Decline,
    /// "Remove": the device may no longer control this computer, until the person allows it again.
    Remove,
}

impl Workbench {
    /// Keeps that `device`, one of the person's trusted devices, tried to control this computer without a grant here, so
    /// the computer asks the person. Nothing is kept while Remote control is off: the device hears that instead.
    pub(crate) fn control_asked(&self, backend: &dyn Backend, device: &str, client: Option<&str>) {
        let (identity, trust) = (backend.identity(), backend.device_trust());
        if !self.store().control_enabled_in(identity, trust).unwrap_or(false) {
            return;
        }
        if let Err(error) = self.store().control_ask(identity, device, client, crate::now_ms()) {
            eprintln!("nexus-workbench: a device's request to control this computer was not kept: {error}");
        }
    }

    /// Whether `device` may control this computer as the kind it is: a browser (it said so now, or before here) only
    /// while the organization lets its people open sessions in a browser. A settings read that fails refuses a browser.
    pub(crate) async fn controller_kind_allowed(
        &self,
        backend: &dyn Backend,
        device: &str,
        client: Option<&str>,
    ) -> bool {
        let browser = client == Some(BROWSER)
            || self
                .store()
                .control_client(backend.identity(), device)
                .ok()
                .flatten()
                .as_deref()
                == Some(BROWSER);
        !browser || backend.web_sessions().await.unwrap_or(false)
    }

    /// The devices that wait for the person's answer, named as the last directory read named them.
    pub(crate) fn control_ask_list(&self, backend: &dyn Backend) -> Vec<ControlAsk> {
        // nosemgrep: rust-permissive-default -- display only: an unreadable store shows no request
        let asks = self
            .store()
            .control_asks(backend.identity(), crate::now_ms())
            .unwrap_or_default();
        asks.into_iter()
            .map(|ask| ControlAsk {
                name: backend.device_name(&ask.device_id),
                browser: ask.client.as_deref() == Some(BROWSER),
                device_id: ask.device_id,
                asked_at: ask.asked_at,
            })
            .collect()
    }

    /// The person's answer about `device` on this computer. Only this computer's person answers: no Gateway answer
    /// calls it.
    pub fn answer_controller(&self, device: &str, answer: ControllerAnswer) -> Result<Settings> {
        let backend = self
            .inner
            .host
            .session_sync()
            .ok_or("Remote control needs encrypted session sync.")?;
        if !self.sync_current(backend.as_ref()) {
            return Err("Account changed.".into());
        }
        let (identity, now) = (backend.identity(), crate::now_ms());
        match answer {
            ControllerAnswer::Allow => self.store().control_allow(identity, device, now)?,
            ControllerAnswer::Decline => self.store().control_decline(identity, device, now)?,
            ControllerAnswer::Remove => {
                self.store().control_revoke(identity, device)?;
            }
        }
        self.code_control()
    }
}
