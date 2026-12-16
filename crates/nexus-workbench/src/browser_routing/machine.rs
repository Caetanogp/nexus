//! A cloud machine's own browser, as the app sees it. The machine's host serves `nexus_browser` on a headless Chromium
//! of its own (nexus-host's `cloud_browser`). After each agent action it pushes the session's tabs ([`EVENT`], [`Tabs`]),
//! without an image. The app asks for the latest frame ([`FRAME_CALL`], [`FrameAsk`]) only while that session's Browser
//! tab is on screen, and shows the tabs read-only with [`LABEL`].

use serde::{Deserialize, Serialize};

/// The host's push after each agent action on its own browser: a [`Tabs`].
pub const EVENT: &str = "host:browser";
/// The app's call for a tab's latest frame: a [`FrameAsk`]; the answer is a [`Frame`].
pub const FRAME_CALL: &str = "host_browser_frame";
/// The host feature of a machine that runs this browser: the app asks for frames only from such a host, while it is
/// connected, so a sleeping machine never wakes for one.
pub const FEATURE: &str = "machine_browser";
/// What the Browser tab says about these tabs.
pub const LABEL: &str = "Running on the cloud machine";

/// One tab of the machine's browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tab {
    pub tab: String,
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub loading: bool,
}

/// A session's tabs on the machine's browser. `seq` grows with each push, so the app asks for a frame only when it
/// changed. No tabs: the browser closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tabs {
    pub thread: String,
    pub seq: u64,
    #[serde(default)]
    pub active: Option<String>,
    #[serde(default)]
    pub tabs: Vec<Tab>,
}

/// [`FRAME_CALL`]'s arguments: the session, and a tab (else its active tab).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameAsk {
    pub thread: String,
    #[serde(default)]
    pub tab: Option<String>,
}

/// [`FRAME_CALL`]'s answer: a JPEG of the tab's viewport, base64.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Frame {
    pub tab: String,
    pub media_type: String,
    pub data: String,
    pub seq: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_push_and_the_frame_read_as_the_host_writes_them() {
        let tabs: Tabs = serde_json::from_value(json!({"thread":"t1","seq":3,"active":"t-1",
            "tabs":[{"tab":"t-1","url":"https://example.com/","title":"Example","loading":false}]}))
        .expect("tabs");
        assert_eq!(tabs.tabs[0].title, "Example");
        // A closed browser: no tabs.
        let closed: Tabs = serde_json::from_value(json!({"thread":"t1","seq":4})).expect("closed");
        assert!(closed.tabs.is_empty() && closed.active.is_none());
        let ask: FrameAsk = serde_json::from_value(json!({"thread":"t1"})).expect("ask");
        assert_eq!(ask.tab, None);
        let frame = Frame {
            tab: "t-1".into(),
            media_type: "image/jpeg".into(),
            data: "AAAA".into(),
            seq: 3,
        };
        assert_eq!(serde_json::to_value(&frame).expect("json")["mediaType"], "image/jpeg");
    }
}
