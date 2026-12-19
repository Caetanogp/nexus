//! The worn theme's layout in this window (`nexus_desktop_ui::theme_layout`): which Workbench tool opens on
//! start and how wide, and the order of the Workbench's tools (`side_pane/entries.rs`) and the sidebar's places
//! (`sidebar.rs`). Hidden items stay in the palette.
//!
//! The layout comes with the account's theme (`colour_theme_read`), or, until Gateway carries layouts, from
//! `theme-layout.json` beside the app's settings file. `layout.theme` (the palette's Reset layout to default) turns it
//! off on this computer, with an undo that turns it back on.
//!
//! A theme's browser page opens on start only once the person opened its domain from the palette (Open the theme's
//! page): a theme never takes the app to a site the person did not choose.

use gpui_kit::*;
use nexus_desktop_ui::colour_theme;
use nexus_desktop_ui::theme_layout::{self, ThemeLayout};
use nexus_workbench::linked::{OrchCode, OrchError};
use serde_json::{Value, json};

use super::Workspace;
use super::side_pane::Tool;
use crate::services::theme_prefs;

/// The layout this window wears: themes on, the person keeps the theme's layout, and the theme has one.
pub(super) fn worn() -> Option<ThemeLayout> {
    (colour_theme::enabled() && theme_prefs::layout_on())
        .then(theme_layout::active)
        .flatten()
}

/// The worn theme's browser page, if it has one.
pub(super) fn page() -> Option<String> {
    worn()?.focus?.url
}

/// The layout to wear: the account theme's, else the local file's.
fn layout_of(account: Option<&Value>) -> Option<ThemeLayout> {
    account
        .and_then(theme_layout::from_account)
        .or_else(|| theme_prefs::local_layout().as_ref().and_then(theme_layout::parse))
}

// Free functions over the window's Workspace rather than another `impl Workspace` file (apps/desktop/ARCHITECTURE.md):
// the layout's state lives in `nexus_desktop_ui::theme_layout` and `theme_prefs`; these only open what it names.

/// The window's first frame: wear the local layout until the account's theme is read.
pub(super) fn start(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if !colour_theme::enabled() {
        return;
    }
    if theme_layout::active().is_none() && theme_layout::set_active(layout_of(None)) {
        cx.refresh_windows();
    }
    open_focus(ws, window, cx);
}

/// The account's theme was read: wear its layout. A failed read keeps the one worn now.
pub(super) fn read(
    ws: &mut Workspace,
    answer: &Result<Value, String>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Ok(answer) = answer else {
        return;
    };
    if !colour_theme::enabled() {
        return;
    }
    if theme_layout::set_active(layout_of(Some(answer))) {
        cx.refresh_windows();
    }
    open_focus(ws, window, cx);
}

/// Open the theme's focused tool, once per launch: its page too when the person allowed its domain.
fn open_focus(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if worn().is_none() {
        return;
    }
    let Some(focus) = theme_layout::take_focus() else {
        return;
    };
    let Some(tool) = Tool::from_id(&focus.tool) else {
        return;
    };
    if let Some(share) = focus.width {
        ws.share_side_width(share as f32, window);
    }
    let allowed = focus
        .url
        .as_deref()
        .filter(|url| theme_layout::https_domain(url).is_some_and(|domain| theme_prefs::domains().contains(&domain)));
    match allowed {
        Some(url) => ws.show_in_side_browser(url, window, cx),
        None => ws.pick_tool(tool, window, cx),
    }
}

/// The palette's Open the theme's page: open it and allow its domain from now on.
pub(super) fn open_page(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(url) = page() else {
        return;
    };
    if let Some(domain) = theme_layout::https_domain(&url)
        && let Err(error) = theme_prefs::allow_domain(&domain)
    {
        log::warn!("theme page domain not kept: {error}");
    }
    ws.show_in_side_browser(&url, window, cx);
}

/// `layout.theme`: wear the theme's layout (`on`) or Nexus's own. Answers `{"on", "changed"}` for the undo.
pub(super) fn set(on: bool, cx: &mut Context<Workspace>) -> Result<Value, OrchError> {
    let was = theme_prefs::layout_on();
    if was != on {
        theme_prefs::save_layout_on(on)
            .map_err(|why| OrchError::new(OrchCode::Failed, format!("The layout did not change. {why}")))?;
        cx.refresh_windows();
    }
    Ok(json!({ "on": on, "changed": was != on }))
}
