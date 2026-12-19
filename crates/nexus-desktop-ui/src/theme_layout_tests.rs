use serde_json::json;

use super::*;

#[test]
fn a_research_layout_focuses_the_browser_and_hides_what_the_palette_still_opens() {
    let layout = parse(&json!({
        "focus": {"tool": "browser", "width": 0.6, "url": "https://arxiv.org/list/cs.AI/recent"},
        "sidePane": {"tabs": ["browser", "files", "artifacts", "agents", "side-chat"]},
        "sidebar": ["new-session", "search", "inbox", "assistant", "more"],
    }))
    .expect("a layout");
    let focus = layout.focus.expect("a focus");
    assert_eq!(focus.tool, "browser");
    assert_eq!(focus.width, Some(0.6));
    assert!(focus.opens_on_start(), "on by default");
    assert_eq!(
        https_domain(focus.url.as_deref().expect("a page")).as_deref(),
        Some("arxiv.org")
    );
    assert_eq!(
        arrange(TOOLS.iter().copied(), layout.tools.as_deref()),
        ["browser", "files", "artifacts", "agents", "side-chat"]
    );
    assert_eq!(
        arrange(PLACES.iter().copied(), layout.places.as_deref()),
        ["new-session", "search", "inbox", "assistant", "more"]
    );
}

#[test]
fn a_layout_that_hides_an_essential_or_names_an_unknown_item_is_refused() {
    for refused in [
        // Inbox is essential.
        json!({"sidebar": ["assistant", "new-session", "search", "artifacts", "more"]}),
        // Agents and Side chat have no palette row, so they may not be hidden.
        json!({"sidePane": {"tabs": ["changes", "files", "browser", "terminal", "artifacts"]}}),
        json!({"sidePane": {"tabs": ["changes", "files", "browser", "terminal", "artifacts", "agents", "side-chat", "radio"]}}),
        json!({"sidePane": {"tabs": ["agents", "agents", "artifacts", "side-chat"]}}),
        json!({"sidePane": {"tabs": ["artifacts", "agents", "side-chat"], "width": 3}}),
        json!({"css": "body { display: none }"}),
        json!({"focus": {"tool": "side-chat"}}),
        // A focused tool the layout hides could not open.
        json!({"focus": {"tool": "browser"}, "sidePane": {"tabs": ["artifacts", "agents", "side-chat"]}}),
    ] {
        assert_eq!(parse(&refused), None, "{refused}");
    }
}

#[test]
fn the_focus_keeps_the_main_area_room_and_opens_only_https_pages_in_the_browser() {
    for refused in [
        json!({"focus": {"tool": "browser", "width": 0.9}}),
        json!({"focus": {"tool": "browser", "width": 0.1}}),
        json!({"focus": {"tool": "browser", "url": "http://arxiv.org"}}),
        json!({"focus": {"tool": "browser", "url": "https://user:pass@arxiv.org"}}),
        json!({"focus": {"tool": "browser", "url": "javascript:alert(1)"}}),
        json!({"focus": {"tool": "terminal", "url": "https://arxiv.org"}}),
    ] {
        assert_eq!(parse(&refused), None, "{refused}");
    }
    assert!(parse(&json!({"focus": {"tool": "terminal", "openOnStart": false}})).is_some());
}

#[test]
fn the_account_layout_is_the_selected_imported_themes() {
    let answer = json!({
        "selected": "custom-research",
        "imported": [
            {"id": "custom-dev", "theme": {"layout": {"focus": {"tool": "terminal"}}}},
            {"id": "custom-research", "theme": {"layout": {"focus": {"tool": "browser"}}}},
        ],
    });
    let layout = from_account(&answer).expect("the selected theme's layout");
    assert_eq!(layout.focus.map(|focus| focus.tool).as_deref(), Some("browser"));
    assert_eq!(from_account(&json!({"selected": "graphite", "imported": []})), None);
}

#[test]
fn arranging_skips_what_this_screen_cannot_open() {
    let order = vec!["browser".to_string(), "terminal".to_string(), "changes".to_string()];
    // At home only Browser and Terminal open.
    assert_eq!(arrange(["browser", "terminal"], Some(&order)), ["browser", "terminal"]);
    assert_eq!(arrange(["terminal", "browser"], None), ["terminal", "browser"]);
}
