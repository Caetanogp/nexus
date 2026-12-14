//! The breadcrumb before a subsession's title in its top bar: "Fix the login › Write the tests", for a session another
//! session started (`start_session`, its `parent_thread_id`). The parent's part opens that session. It is the sub-agent
//! view's breadcrumb (`agent_view.rs`, `render_agent_bar`) in the session's own bar, and the canon's "Parent chevron"
//! (`nav.yaml` `session_row.parent-chevron`) read from the child's side. The sidebar nests a subsession under its
//! parent only when both share a project (`session_tree.rs`); the crumb names the parent either way. A sub-agent is its
//! agent's own helper inside the session, never a session of its own, so it has no crumb.
//!
//! A grandchild's crumb names only its direct parent: one step up, as the row's nesting shows one level at a time. The
//! parent's own bar names its parent in turn.
//!
//! The rule is [`started_from`]; the top bar draws it (`code_title.rs`).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::cross_project::shorten;
use super::{Workspace, glyph};
use crate::code::CodeSession;
use crate::palette::Palette;

/// The most characters the parent's title takes in the crumb.
const TITLE_BUDGET: usize = 40;

/// The crumb's widest, in pixels: the child's own title keeps the rest of the bar.
pub(super) const CRUMB_MAX: f32 = 220.;

/// The parent's part of the breadcrumb, and the session a click opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StartedFrom {
    /// The parent's title, cut to [`TITLE_BUDGET`]; "Parent session" when the app does not list it.
    pub label: String,
    /// The parent, while the app lists it; None leaves the crumb as plain text.
    pub open: Option<String>,
}

/// The crumb for `session`, given its parent as the app lists it (`parent`). None for a session no other one started,
/// and for a side chat: its parent is the session it sits beside.
pub(super) fn started_from(session: &CodeSession, parent: Option<&CodeSession>) -> Option<StartedFrom> {
    let id = session.parent.as_deref().filter(|id| *id != session.id)?;
    if session.side_chat {
        return None;
    }
    let parent = parent.filter(|parent| parent.id == id);
    let label = parent
        .map(|parent| parent.title.trim())
        .filter(|title| !title.is_empty())
        .map_or_else(|| "Parent session".to_string(), |title| shorten(title, TITLE_BUDGET));
    Some(StartedFrom {
        label,
        open: parent.map(|parent| parent.id.clone()),
    })
}

/// The parent's crumb and the chevron after it, before the title. A listed parent opens on click.
pub(super) fn started_from_tag(link: StartedFrom, palette: Palette, cx: &mut Context<Workspace>) -> AnyElement {
    let crumb = div()
        .id("title-parent-crumb")
        .debug_selector(|| "title-parent-crumb".into())
        .min_w(px(0.))
        .max_w(px(CRUMB_MAX))
        .h(px(28.))
        .flex()
        .items_center()
        .px(px(4.))
        .rounded(px(6.))
        .truncate()
        .text_color(palette.muted)
        .child(link.label);
    let crumb = match link.open {
        Some(id) => crumb
            .cursor_pointer()
            .hover(|style| style.bg(palette.hover).text_color(palette.foreground))
            .tooltip(|window, cx| Tooltip::new("Open the parent session").build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.open_code(&id, window, cx);
            }))
            .into_any_element(),
        None => crumb.into_any_element(),
    };
    h_flex()
        .flex_shrink_1()
        .min_w(px(0.))
        .gap(px(2.))
        .child(crumb)
        .child(glyph(Lucide::ChevronRight, palette.faint).size(px(12.)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` brings GPUI's own `test` attribute: the standard one is meant here.
    use core::prelude::v1::test;

    fn session(id: &str, title: &str, parent: Option<&str>) -> CodeSession {
        let mut thread: nexus_workbench::event::ThreadSummary = serde_json::from_value(serde_json::json!({
            "id": id, "projectId": "p", "title": title, "agent": "claude", "model": null, "permissionMode": "default",
            "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [], "contextTokens": null,
            "contextWindow": null, "createdAt": 0, "updatedAt": 1, "archived": false,
        }))
        .expect("thread");
        thread.parent_thread_id = parent.map(str::to_string);
        CodeSession::of(thread)
    }

    #[test]
    fn a_subsession_crumb_names_its_parent_and_opens_it() {
        let lead = session("lead", "Fix the login", None);
        let child = session("child", "Write the tests", Some("lead"));
        assert_eq!(
            started_from(&child, Some(&lead)),
            Some(StartedFrom {
                label: "Fix the login".into(),
                open: Some("lead".into()),
            })
        );
        assert_eq!(started_from(&lead, None), None, "no session started it");
    }

    #[test]
    fn a_grandchild_names_only_its_direct_parent() {
        let child = session("child", "Write the tests", Some("lead"));
        let grandchild = session("grand", "Check the fixtures", Some("child"));
        let crumb = started_from(&grandchild, Some(&child)).unwrap();
        assert_eq!(crumb.label, "Write the tests");
        assert_eq!(crumb.open.as_deref(), Some("child"));
    }

    #[test]
    fn a_parent_the_app_does_not_list_is_named_without_a_link() {
        let child = session("child", "Write the tests", Some("gone"));
        let other = session("other", "Something else", None);
        let unlinked = Some(StartedFrom {
            label: "Parent session".into(),
            open: None,
        });
        assert_eq!(started_from(&child, None), unlinked);
        assert_eq!(started_from(&child, Some(&other)), unlinked, "not its parent");
        let mut untitled = session("lead", "Fix the login", None);
        untitled.title = "  ".into();
        let child = session("child", "Write the tests", Some("lead"));
        assert_eq!(started_from(&child, Some(&untitled)).unwrap().label, "Parent session");
    }

    #[test]
    fn a_side_chat_and_a_self_link_have_no_crumb() {
        let lead = session("lead", "Fix the login", None);
        let mut side = session("side", "Ask", Some("lead"));
        side.side_chat = true;
        assert_eq!(started_from(&side, Some(&lead)), None);
        let looped = session("loop", "Odd", Some("loop"));
        assert_eq!(started_from(&looped, Some(&looped)), None);
    }

    #[test]
    fn a_long_parent_title_is_cut() {
        let lead = session("lead", &"a".repeat(80), None);
        let child = session("child", "Child", Some("lead"));
        let label = started_from(&child, Some(&lead)).unwrap().label;
        assert!(label.ends_with('…'), "{label}");
        assert!(label.chars().count() <= TITLE_BUDGET);
    }
}
