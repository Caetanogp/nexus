//! The name a machine shows in the app. A cloud machine never shows its session's title: it is "Cloud", with its size
//! and specs where the view has room. A server and this computer keep their own names.

use crate::settings::{CloudSetting, MachineSetting};

/// What a compact view (a chip, an Inbox row, a menu) calls any cloud machine.
pub const CLOUD: &str = "Cloud";

/// How much room the view has for a machine's label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Room {
    /// A chip, an Inbox row or a menu: "Cloud".
    Compact,
    /// A list with room, such as Settings or the machine picker: "Cloud · Large · 8 vCPU, 16 GB".
    Wide,
}

/// A cloud machine's size and specs, as Gateway lists them (`type` or `size`, `vcpu`, `memoryGB`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CloudSpecs<'a> {
    pub size: &'a str,
    pub vcpu: Option<u32>,
    pub memory_gb: Option<u32>,
}

impl<'a> CloudSpecs<'a> {
    pub fn of(cloud: &'a CloudSetting) -> CloudSpecs<'a> {
        CloudSpecs {
            size: &cloud.size,
            vcpu: cloud.vcpu,
            memory_gb: cloud.memory_gb,
        }
    }
}

/// A cloud machine's label for a view with `room`. A size the app does not know is left out, and so are specs that
/// Gateway did not send.
pub fn cloud_label(specs: CloudSpecs, room: Room) -> String {
    if room == Room::Compact {
        return CLOUD.to_string();
    }
    let mut parts = vec![CLOUD.to_string()];
    if let Some(size) = size_name(specs.size) {
        parts.push(size.to_string());
    }
    let specs = match (specs.vcpu, specs.memory_gb) {
        (Some(vcpu), Some(memory)) => Some(format!("{vcpu} vCPU, {memory} GB")),
        (Some(vcpu), None) => Some(format!("{vcpu} vCPU")),
        (None, Some(memory)) => Some(format!("{memory} GB")),
        (None, None) => None,
    };
    parts.extend(specs);
    parts.join(" · ")
}

/// A saved machine's label: a cloud machine's from [`cloud_label`], any other machine's own name.
pub fn machine_label(machine: &MachineSetting, room: Room) -> String {
    match &machine.cloud {
        Some(cloud) => cloud_label(CloudSpecs::of(cloud), room),
        None if machine.kind == "cloud" => cloud_label(CloudSpecs::default(), room),
        None => machine.name.clone(),
    }
}

/// Gateway's machine size (`small`, `default`, `large`, `xlarge`) in words.
fn size_name(size: &str) -> Option<&'static str> {
    match size.trim().to_ascii_lowercase().as_str() {
        "small" => Some("Small"),
        "default" => Some("Default"),
        "large" => Some("Large"),
        "xlarge" => Some("Extra large"),
        _ => None,
    }
}

#[cfg(test)]
#[path = "machine_label_tests.rs"]
mod tests;
