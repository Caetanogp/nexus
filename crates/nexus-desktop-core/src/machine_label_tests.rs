use super::*;
use crate::settings::{CloudSetting, MachineSetting};

fn specs(size: &str, vcpu: Option<u32>, memory_gb: Option<u32>) -> CloudSpecs<'_> {
    CloudSpecs { size, vcpu, memory_gb }
}

#[test]
fn compact_is_cloud_whatever_the_size() {
    assert_eq!(cloud_label(specs("large", Some(8), Some(16)), Room::Compact), "Cloud");
    assert_eq!(cloud_label(CloudSpecs::default(), Room::Compact), "Cloud");
}

#[test]
fn wide_names_the_size_and_specs() {
    assert_eq!(
        cloud_label(specs("large", Some(8), Some(16)), Room::Wide),
        "Cloud · Large · 8 vCPU, 16 GB"
    );
    assert_eq!(
        cloud_label(specs("xlarge", Some(16), Some(32)), Room::Wide),
        "Cloud · Extra large · 16 vCPU, 32 GB"
    );
    assert_eq!(
        cloud_label(specs("small", Some(2), Some(4)), Room::Wide),
        "Cloud · Small · 2 vCPU, 4 GB"
    );
    assert_eq!(
        cloud_label(specs("default", Some(4), Some(8)), Room::Wide),
        "Cloud · Default · 4 vCPU, 8 GB"
    );
}

#[test]
fn wide_leaves_out_what_gateway_did_not_send() {
    assert_eq!(cloud_label(specs("large", None, None), Room::Wide), "Cloud · Large");
    assert_eq!(
        cloud_label(specs("large", Some(8), None), Room::Wide),
        "Cloud · Large · 8 vCPU"
    );
    assert_eq!(
        cloud_label(specs("large", None, Some(16)), Room::Wide),
        "Cloud · Large · 16 GB"
    );
    assert_eq!(cloud_label(specs("", None, None), Room::Wide), "Cloud");
}

#[test]
fn wide_leaves_out_an_unknown_size() {
    assert_eq!(
        cloud_label(specs("huge", Some(64), Some(256)), Room::Wide),
        "Cloud · 64 vCPU, 256 GB"
    );
}

#[test]
fn a_cloud_machine_never_shows_its_saved_name() {
    let machine = MachineSetting {
        id: "m1".into(),
        name: "Fix the login bug in the settings page".into(),
        kind: "cloud".into(),
        ssh: String::new(),
        cloud: Some(CloudSetting {
            size: "large".into(),
            vcpu: Some(8),
            memory_gb: Some(16),
            title: Some("Fix the login bug in the settings page".into()),
            ..Default::default()
        }),
    };
    assert_eq!(machine_label(&machine, Room::Compact), "Cloud");
    assert_eq!(machine_label(&machine, Room::Wide), "Cloud · Large · 8 vCPU, 16 GB");
    let without_setting = MachineSetting { cloud: None, ..machine };
    assert_eq!(machine_label(&without_setting, Room::Compact), "Cloud");
}

#[test]
fn a_server_keeps_its_name() {
    let server = MachineSetting {
        id: "s1".into(),
        name: "build-box".into(),
        kind: "ssh".into(),
        ssh: "me@build-box".into(),
        cloud: None,
    };
    assert_eq!(machine_label(&server, Room::Compact), "build-box");
    assert_eq!(machine_label(&server, Room::Wide), "build-box");
}
