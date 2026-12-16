use serde_json::{Value, json};

/// The tools, as `tools/list` gives them. Every page tool names a tab (from `browser_tabs`); without one, the tab on
/// screen.
pub fn tool_definitions() -> Vec<Value> {
    let tab = json!({"type":"string","maxLength":64,"description":"The tab's id from browser_tabs. Default: this session's active agent tab, or its visible tab before first use."});
    let only_tab = json!({"type":"object","properties":{"tab":tab},"additionalProperties":false});
    let selector = json!({"type":"object","properties":{"selector":{"type":"string","maxLength":2000},"tab":tab},"required":["selector"],"additionalProperties":false});
    vec![
        json!({"name":"browser_open","description":"Open an HTTP or HTTPS website or local server in this session. On first use, Nexus opens Browser and waits for the person's Allow control or Trust all tabs choice, with a desktop notification when they are away. Authorized tabs work while hidden. Reusing the current address preserves its page state.","inputSchema":{"type":"object","properties":{"url":{"type":"string"},"tab":tab},"required":["url"],"additionalProperties":false}}),
        json!({"name":"browser_read","description":"Read the authorized browser page, field labels, and selectors, even while its pane is hidden. Waits for navigation to finish. Use browser_open first for a new website. Do not substitute desktop capture if access is declined.","inputSchema":only_tab,"annotations":{"readOnlyHint":true}}),
        json!({"name":"browser_click","description":"Click an element by a selector returned by browser_read.","inputSchema":selector}),
        json!({"name":"browser_type","description":"Fill an enabled text field, or choose a select option by its exact value or visible label from browser_read. Focuses the field and dispatches input and change events. Never types a password, card number or ID: such a field is refused and handed to the person, who fills it themselves.","inputSchema":{"type":"object","properties":{"selector":{"type":"string","maxLength":2000},"text":{"type":"string","maxLength":16000},"tab":tab},"required":["selector","text"],"additionalProperties":false}}),
        json!({"name":"browser_screenshot","description":"Capture only the authorized tab's webpage viewport, including when its pane is hidden. Never capture the desktop or the Nexus window as a substitute. Report a closed-tab or authorization error to the person. To show the capture in your reply, give a filename: it is saved under .nexus/artifacts/ in the project and the result names the saved path to link.", "inputSchema":{"type":"object","properties":{"filename":{"type":"string","maxLength":120,"description":"A .png file name (letters, digits, '.', '_', '-'), such as login.png, saved as .nexus/artifacts/<filename>."},"tab":tab},"additionalProperties":false}}),
        json!({"name":"browser_console","description":"Read the preview's latest console messages and errors.","inputSchema":only_tab,"annotations":{"readOnlyHint":true}}),
        json!({"name":"browser_back","description":"Go back in this tab's native browser history, preserving saved page state.","inputSchema":only_tab}),
        json!({"name":"browser_forward","description":"Go forward in this tab's native browser history.","inputSchema":only_tab}),
        json!({"name":"browser_reload","description":"Reload this tab from the website. Use this when fresh content is needed.","inputSchema":only_tab}),
        json!({"name":"browser_tabs","description":"List the session browser's tabs: each tab's id, address, and whether it is on screen and allows agent control.","inputSchema":{"type":"object","properties":{},"additionalProperties":false},"annotations":{"readOnlyHint":true}}),
        json!({"name":"browser_new_tab","description":"Open an HTTP or HTTPS address in a new authorized session tab. Keep it in the background when the pane is hidden. Returns the tab's id. The source tab must allow agent control.","inputSchema":{"type":"object","properties":{"url":{"type":"string"}},"required":["url"],"additionalProperties":false}}),
        super::bypass_definition(),
    ]
}
