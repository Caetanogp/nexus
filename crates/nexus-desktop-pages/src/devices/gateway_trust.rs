//! How Gateway trusts a person's devices, and which parts of the Devices page show for it.
//!
//! `GET /v1/devices` names it in a top-level `trust`. With `approvals`, or with no field, a new device waits until a
//! trusted one approves it, and the page shows pairing as before. With `gateway`, Gateway vouches for every device the
//! person signs in on: a computer registers itself at sign-in. Once the person opts in on this computer
//! (`trust_pin.rs`), the page shows no codes, QR codes or approvals.

use serde_json::Value;

/// How Gateway trusts this person's devices.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum DeviceTrust {
    /// A new device waits for approval from a trusted one.
    #[default]
    Approvals,
    /// Gateway trusts every device the person signs in on.
    Gateway,
}

/// The mode in `GET /v1/devices`'s answer. An absent or unknown value reads as approvals, so nothing changes for it.
pub(super) fn read_device_trust(value: &Value) -> DeviceTrust {
    match value.get("trust").and_then(Value::as_str) {
        Some("gateway") => DeviceTrust::Gateway,
        _ => DeviceTrust::Approvals,
    }
}

/// The line a pending device shows when its organization turned on "Require approvals for new devices".
pub(super) const ORG_REQUIRES_APPROVALS: &str = "Your organization requires approval for new devices.";

/// Whether the organization requires approvals (`orgRequiresApprovals`). Then `trust` is `approvals` too. An absent
/// or non-boolean value reads as false.
pub(super) fn read_org_requires_approvals(value: &Value) -> bool {
    value.get("orgRequiresApprovals").and_then(Value::as_bool) == Some(true)
}

/// The parts of the Devices page that show. The devices list and Remote control show in both modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Parts {
    /// This device's pairing: its code and QR code, Request approval, Start again, the waiting card, and confirming
    /// the approver's code.
    pub pairing: bool,
    /// Add a device: finding a pending device by its typed code and approving it.
    pub add_device: bool,
    /// The phone connection: Show connection code, its QR code, and approving the device that opened it.
    pub connection_code: bool,
    /// Other computers, joined with a connection link.
    pub remote_computers: bool,
}

/// `preview`: whether the remote pairing preview is on, which shows Other computers in approvals mode.
pub(super) fn parts(trust: DeviceTrust, preview: bool) -> Parts {
    match trust {
        DeviceTrust::Approvals => Parts {
            pairing: true,
            add_device: true,
            connection_code: true,
            remote_computers: preview,
        },
        DeviceTrust::Gateway => Parts {
            pairing: false,
            add_device: false,
            connection_code: false,
            remote_computers: true,
        },
    }
}

/// The Remote control row's line, for the switch as it is now: other devices connect only while it is on.
pub(super) fn control_detail(trust: DeviceTrust, enabled: bool) -> &'static str {
    match (trust, enabled) {
        (DeviceTrust::Gateway, true) => {
            "Devices signed in to your account can start and continue sessions on this computer. Turn off to stop \
             them."
        }
        (DeviceTrust::Gateway, false) => {
            "Turn on to let devices signed in to your account start and continue sessions on this computer."
        }
        (DeviceTrust::Approvals, true) => {
            "Your trusted devices can start and continue sessions on this computer. Commands stay encrypted."
        }
        (DeviceTrust::Approvals, false) => {
            "Turn on to let all your trusted devices start and continue sessions on this computer. Commands stay \
             encrypted."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DeviceTrust, Parts, control_detail, parts, read_device_trust, read_org_requires_approvals};
    use serde_json::json;

    #[test]
    fn an_org_that_requires_approvals_reads_as_approvals_and_says_so() {
        let required = json!({ "trust": "approvals", "orgRequiresApprovals": true, "devices": [] });
        assert!(read_org_requires_approvals(&required));
        assert_eq!(read_device_trust(&required), DeviceTrust::Approvals);
        for other in [
            json!({ "trust": "gateway", "orgRequiresApprovals": false }),
            json!({ "trust": "approvals" }),
            json!({ "orgRequiresApprovals": "true" }),
        ] {
            assert!(!read_org_requires_approvals(&other), "{other}");
        }
    }

    #[test]
    fn reads_the_mode_and_takes_anything_else_as_approvals() {
        assert_eq!(
            read_device_trust(&json!({ "trust": "gateway", "devices": [] })),
            DeviceTrust::Gateway
        );
        assert_eq!(
            read_device_trust(&json!({ "trust": "approvals", "devices": [] })),
            DeviceTrust::Approvals
        );
        for other in [
            json!({ "devices": [] }),
            json!({ "trust": null }),
            json!({ "trust": "Gateway" }),
            json!({ "trust": true }),
        ] {
            assert_eq!(read_device_trust(&other), DeviceTrust::Approvals, "{other}");
        }
    }

    #[test]
    fn approvals_mode_shows_pairing_as_before() {
        let shown = Parts {
            pairing: true,
            add_device: true,
            connection_code: true,
            remote_computers: false,
        };
        assert_eq!(parts(DeviceTrust::Approvals, false), shown);
        assert_eq!(
            parts(DeviceTrust::Approvals, true),
            Parts {
                remote_computers: true,
                ..shown
            }
        );
    }

    #[test]
    fn the_remote_control_line_follows_the_switch() {
        for trust in [DeviceTrust::Gateway, DeviceTrust::Approvals] {
            let (on, off) = (control_detail(trust, true), control_detail(trust, false));
            assert!(
                on.contains("can start") && !on.starts_with("Turn on"),
                "{trust:?} on: {on}"
            );
            assert!(
                off.starts_with("Turn on") && !off.contains("can start"),
                "{trust:?} off: {off}"
            );
        }
    }

    #[test]
    fn gateway_mode_hides_every_code_and_approval_and_shows_other_computers() {
        for preview in [false, true] {
            assert_eq!(
                parts(DeviceTrust::Gateway, preview),
                Parts {
                    pairing: false,
                    add_device: false,
                    connection_code: false,
                    remote_computers: true,
                }
            );
        }
    }
}
