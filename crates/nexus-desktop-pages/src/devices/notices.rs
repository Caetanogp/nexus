//! New-device notices (`GET /v1/devices/notices`): Gateway keeps one open for 7 days after a device registers. The app
//! window shows each as a card ("New device: Ada's iPhone, Mexico, 5 min ago") with "Not me, remove it" and "It was
//! me". Both are signed by this computer's key: a revocation ([`e2e::revocation_message`]) or a dismissal
//! ([`e2e::notice_dismiss_message`]). Gateway takes a dismissal only from a device that registered before the new one.
//!
//! The keychain is read only when Gateway lists a notice: this computer's own notice is hidden, and only a trusted
//! device can act on one.

use gpui_kit::{App, Task};
use nexus_client::devices::{self as routes, Notice};
use nexus_client::e2e::{self, DeviceKey};
use serde_json::json;

use super::{Device, Verb, off_thread, read_devices, stored, this_device};
use crate::gateway::account::AccountGateway;

/// The notices to show, and whether this computer can act on them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeviceNotices {
    pub notices: Vec<Notice>,
    /// Whether this computer is a trusted device, so its buttons can sign.
    pub can_act: bool,
}

/// What the person answers on a notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeAnswer {
    /// "It was me": close the notice.
    ItWasMe,
    /// "Not me, remove it": revoke the device, which closes its notice too.
    NotMe,
}

/// The line under a notice's buttons when this computer cannot sign.
pub const ACT_ELSEWHERE: &str = "Answer it from one of your trusted devices.";

/// Reads the open notices. An older Gateway (404) or a failed read is an error, which the caller shows as no notice.
pub fn read_notices(gateway: AccountGateway, cx: &mut App) -> Task<Result<DeviceNotices, String>> {
    cx.spawn(async move |_| {
        let value = gateway.request(Verb::Get, routes::NOTICES.into(), None).await?;
        let listed = routes::notices(&value, None);
        if listed.is_empty() {
            return Ok(DeviceNotices::default());
        }
        let me = this_computer(&gateway).await.map(|(_, device)| device);
        Ok(shown(listed, me.as_ref()))
    })
}

/// The notices without this computer's own, and whether it may act: only a trusted device signs.
pub(super) fn shown(listed: Vec<Notice>, me: Option<&Device>) -> DeviceNotices {
    let own = me.map(|device| device.id.as_str());
    DeviceNotices {
        notices: listed
            .into_iter()
            .filter(|notice| Some(notice.device_id.as_str()) != own)
            .collect(),
        can_act: me.is_some_and(|device| device.state == "trusted"),
    }
}

/// Answers the notice of `device_id` with this computer's signature.
pub fn answer_notice(
    gateway: AccountGateway,
    device_id: String,
    answer: NoticeAnswer,
    cx: &mut App,
) -> Task<Result<(), String>> {
    cx.spawn(async move |_| {
        let Some((key, me)) = this_computer(&gateway).await.filter(|(_, me)| me.state == "trusted") else {
            return Err(ACT_ELSEWHERE.to_string());
        };
        let (path, body) = signed(&key, &me.id, &device_id, answer)?;
        gateway
            .request_typed(Verb::Post, path, Some(body))
            .await
            .map(|_| ())
            .map_err(|error| routes::refusal(&error))
    })
}

/// The route and body of an answer, signed by `key` as the device `me`.
pub(super) fn signed(
    key: &DeviceKey,
    me: &str,
    device_id: &str,
    answer: NoticeAnswer,
) -> Result<(String, serde_json::Value), String> {
    let refused = |error: e2e::E2eError| error.to_string();
    Ok(match answer {
        NoticeAnswer::ItWasMe => {
            let message = e2e::notice_dismiss_message(device_id).map_err(refused)?;
            (
                routes::dismiss_notice(device_id),
                json!({ "dismisserDeviceId": me, "signature": e2e::b64u(&key.sign(&message)) }),
            )
        }
        NoticeAnswer::NotMe => {
            let message = e2e::revocation_message(device_id).map_err(refused)?;
            (
                routes::revoke(device_id),
                json!({ "revokerDeviceId": me, "signature": e2e::b64u(&key.sign(&message)) }),
            )
        }
    })
}

/// This computer's key and its row in the directory, if Gateway lists it.
async fn this_computer(gateway: &AccountGateway) -> Option<(DeviceKey, Device)> {
    let url = gateway.url().to_string();
    let key = off_thread(move || stored(&url)).await.ok()??;
    let directory = gateway.request(Verb::Get, routes::DEVICES.into(), None).await.ok()?;
    let devices = read_devices(&directory);
    let me = this_device(
        &devices,
        &e2e::b64u(&key.encryption_key()),
        &e2e::b64u(&key.signing_key()),
    )?
    .clone();
    Some((key, me))
}

#[cfg(test)]
mod tests {
    use super::{NoticeAnswer, shown, signed};
    use crate::devices::read_devices;
    use nexus_client::devices::notices;
    use nexus_client::e2e::{self, DeviceKey};
    use serde_json::json;

    fn listed() -> Vec<nexus_client::devices::Notice> {
        notices(
            &json!({ "notices": [
                { "deviceId": "dev_new", "name": "Ada's iPhone", "country": "MX", "createdAt": 2, "state": "pending" },
                { "deviceId": "dev_me", "name": "This Mac", "country": null, "createdAt": 1, "state": "trusted" },
            ]}),
            None,
        )
    }

    fn me(state: &str) -> crate::devices::Device {
        read_devices(&json!({ "devices": [{
            "id": "dev_me", "name": "This Mac", "encryptionKey": "a", "signingKey": "b", "state": state,
            "createdAt": "2026-12-01T00:00:00Z",
        }]}))
        .remove(0)
    }

    #[test]
    fn this_computers_own_notice_is_hidden_and_only_a_trusted_one_acts() {
        let trusted = shown(listed(), Some(&me("trusted")));
        assert_eq!(trusted.notices.len(), 1);
        assert_eq!(trusted.notices[0].device_id, "dev_new");
        assert!(trusted.can_act);
        assert!(!shown(listed(), Some(&me("pending"))).can_act);
        let unknown = shown(listed(), None);
        assert_eq!(
            unknown.notices.len(),
            2,
            "with no key, nothing is known to be this computer"
        );
        assert!(!unknown.can_act);
    }

    #[test]
    fn each_answer_signs_its_own_message() {
        let key = DeviceKey::generate();
        let (path, body) = signed(&key, "dev_me", "dev_new", NoticeAnswer::ItWasMe).expect("signed");
        assert_eq!(path, "/v1/devices/dev_new/notice/dismiss");
        assert_eq!(body["dismisserDeviceId"], "dev_me");
        let signature = body["signature"].as_str().expect("signature");
        let message = "nexus-device-notice-dismiss:v1:dev_new";
        let bytes = crate::devices::b64u_decode(signature).expect("base64url");
        assert!(e2e::verify(&key.signing_key(), message, &bytes));

        let (path, body) = signed(&key, "dev_me", "dev_new", NoticeAnswer::NotMe).expect("signed");
        assert_eq!(path, "/v1/devices/dev_new/revoke");
        assert_eq!(body["revokerDeviceId"], "dev_me");
        let bytes = crate::devices::b64u_decode(body["signature"].as_str().expect("signature")).expect("b64");
        assert!(e2e::verify(
            &key.signing_key(),
            "nexus-device-revoke:v1:dev_new",
            &bytes
        ));
        assert!(signed(&key, "dev_me", "dev:bad", NoticeAnswer::ItWasMe).is_err());
    }
}
