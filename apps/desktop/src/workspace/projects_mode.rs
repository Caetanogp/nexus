//! The project cloud parts that the projects mode (`models/projects_mode.rs`) decides: the project menu's Members,
//! Setup and Secrets, which open the project page (`project_page/`), and the row's setup status chip. In Local mode the
//! chip shows nothing, and the menu rows open the page with every write off.
//!
//! The menu and the chip take the row's [`CloudLink`] (`Workspace::project_link`, `org_scope.rs`): `None` draws
//! nothing. The run-location row takes the window's [`Cloud`] (`Workspace::project_cloud`, `org_scope.rs`).

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::cloud_default::{Why, why_action, why_line};
use super::project_page::Tab;
use crate::gateway::Account;
use crate::models::project_parts_parse::Setup;
use crate::models::project_store::SetupStatus;
use crate::models::projects_mode::{Mode, unavailable_line};
use crate::palette::Palette;

pub(super) use crate::ui::menu::UNAVAILABLE;
/// The setup line key of the unavailable note: nobody in the app can fix it, so nothing waits on it.
const NOTE_KEY: &str = "projects:off";
/// The line under the project's row in Runs on while its default can't apply (setup not checked, offline).
const BLOCKED_KEY: &str = "launch-cloud-default-blocked";
/// The button under that line: the project's page on Setup.
const SETUP_BUTTON: &str = "launch-cloud-default-setup";
const CLOUD_DEFAULT: &str = "Cloud by default for this project";
const CLOUD_DEFAULT_HINT: &str = "New sessions here start in the cloud";

/// How the project cloud parts are drawn while an account is on screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Cloud {
    /// Gateway mode: drawn enabled.
    Available,
    /// Local mode: drawn greyed, with this one quiet line.
    Unavailable(SharedString),
}

impl Cloud {
    /// The parts for `account` in `mode`: none without an account, whose organization they belong to, except in
    /// Gateway mode before the account is read (offline): its saved projects' parts.
    pub(super) fn of(account: Option<&Account>, mode: Mode) -> Option<Self> {
        if mode.gateway() {
            return Some(Cloud::Available);
        }
        let account = account?;
        let org = if account.org_name.is_empty() {
            &account.org
        } else {
            &account.org_name
        };
        Some(Cloud::Unavailable(unavailable_line(org).into()))
    }

    /// The one quiet line while the parts are unavailable.
    pub(super) fn unavailable(&self) -> Option<SharedString> {
        match self {
            Cloud::Available => None,
            Cloud::Unavailable(line) => Some(line.clone()),
        }
    }
}

/// What a project row's cloud parts need (`Workspace::project_link`, `org_scope.rs`): how they are drawn, the
/// chip's setup answer, and what opens the project page on a tab. None for a row with nothing to open: no account in
/// Local mode, or, in Gateway mode, a folder in no Gateway project.
#[derive(Clone)]
pub(super) struct CloudLink {
    pub cloud: Cloud,
    /// Gateway mode: the project's last setup answer, once read.
    pub setup: Option<Setup>,
    /// The row's id, for the chip's element id.
    pub row: String,
    pub open: Rc<dyn Fn(Tab, &mut Window, &mut App)>,
}

/// A project's menu: "Project settings…" after a divider (design `pag_8x0WthVvlrT8`, board S1). It opens the
/// project's settings on General, in both modes: offline the page says what it cannot load, and in Local mode it
/// carries the unavailable line. Members, Setup and Secrets are its tabs.
pub(super) fn cloud_parts(link: Option<CloudLink>, palette: Palette) -> Option<AnyElement> {
    let open = link?.open;
    let row = super::sidebar::menu_row("project-settings", Lucide::Settings, "Project settings…", palette)
        .debug_selector(|| "project-settings".into())
        .on_click(move |_, window, cx| {
            // The click never reaches the row under the menu.
            cx.stop_propagation();
            open(Tab::General, window, cx);
        });
    Some(
        v_flex()
            .child(div().my(px(4.)).h(px(1.)).bg(palette.border))
            .child(row)
            .into_any_element(),
    )
}

/// What a row in Runs on does when it is picked.
pub(super) type RowAction = Rc<dyn Fn(&mut Window, &mut App)>;

/// The project's row in Gateway mode, in a Gateway project (`cloud_default.rs`).
pub(super) struct DefaultRow {
    /// The new session follows the project's cloud default.
    pub checked: bool,
    /// Why the cloud default can't apply now (setup not checked, offline): the row is greyed with this line.
    pub blocked: Option<Why>,
    /// Opens the project's page on Setup, under the line while its setup is not checked.
    pub open_setup: Option<RowAction>,
    /// Picks the project's default.
    pub pick: RowAction,
}

/// The run-location menu's "Cloud by default for this project" row. In Local mode it is greyed with the line. In
/// Gateway mode it shows only in a Gateway project: checked while the session follows the project's cloud default,
/// greyed with why while it can't.
pub(super) fn cloud_default_row(cloud: Option<Cloud>, row: Option<DefaultRow>, palette: Palette) -> Option<AnyElement> {
    let still = || {
        unavailable(super::code_dock::menu_row_still(
            "launch-machine-cloud-default",
            CLOUD_DEFAULT.into(),
            Some(CLOUD_DEFAULT_HINT.into()),
            false,
            palette,
        ))
        .on_click(|_, _, cx| cx.stop_propagation())
    };
    if let Some(line) = cloud?.unavailable() {
        return Some(
            v_flex()
                .child(still())
                .child(note(NOTE_KEY, line, palette))
                .into_any_element(),
        );
    }
    let row = row?;
    if let Some(why) = row.blocked {
        let line = v_flex()
            .child(still())
            .child(note(BLOCKED_KEY, why_line(why).into(), palette));
        // Why it runs here, and the one way to change it: the project's own setup. Offline has no page to open.
        let (Some(label), Some(open)) = (why_action(why), row.open_setup) else {
            return Some(line.into_any_element());
        };
        return Some(
            line.child(
                h_flex().px(px(10.)).pb(px(6.)).child(
                    crate::pages::ui::ghost_button(SETUP_BUTTON, label, palette)
                        .debug_selector(|| SETUP_BUTTON.into())
                        .text_size(px(12.))
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            open(window, cx);
                        }),
                ),
            )
            .into_any_element(),
        );
    }
    let pick = row.pick;
    Some(
        super::code_dock::menu_row(
            "launch-machine-cloud-default",
            CLOUD_DEFAULT.into(),
            Some(CLOUD_DEFAULT_HINT.into()),
            row.checked,
            palette,
        )
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            pick(window, cx);
        })
        .into_any_element(),
    )
}

/// A project row's setup status chip (design board CHIP). Cloud ready is a quiet cloud; Not checked an outlined word;
/// Verifying an arc and a word; Failed a red dot and a word on a faint red fill. Hover says what it means; a click
/// opens the page on Setup. Nothing shows until the status is read, and nothing shows in Local mode.
///
/// A project with no setup shows nothing: setup is optional, so a new project is ready as it is and nothing asks the
/// person to set it up (`has_setup`).
pub(super) fn status_slot(link: Option<CloudLink>, palette: Palette) -> Option<AnyElement> {
    let link = link?;
    if link.cloud.unavailable().is_some() {
        return None;
    }
    let id = SharedString::from(format!("project-status-{}", link.row));
    let setup = link.setup.filter(has_setup)?;
    let status = setup.status?;
    let tip = chip_tip(&setup);
    let mark_id = format!("project-setup-{}", link.row);
    let chip = h_flex()
        .id(id)
        .debug_selector(move || format!("project-status-{}", chip_key(status)))
        .flex_none()
        .h(px(20.))
        .gap(px(4.))
        .rounded(px(crate::tokens::radius::INLINE))
        .text_size(px(11.5))
        .text_color(palette.muted)
        .cursor_pointer()
        .hover(|style| style.bg(palette.selected))
        .map(|chip| match status {
            SetupStatus::Ok => chip
                .w(px(16.))
                .justify_center()
                .child(Icon::new(Lucide::Cloud).size(px(12.)).text_color(palette.icon)),
            SetupStatus::Unknown => chip
                .px(px(6.))
                .border_1()
                .border_color(palette.border)
                .child("Not checked"),
            SetupStatus::Verifying => chip
                .px(px(6.))
                .child(verifying_mark(&mark_id, palette))
                .child("Verifying"),
            SetupStatus::Failed => chip
                .px(px(6.))
                .bg(palette.status_failed.opacity(0.10))
                .text_color(palette.foreground)
                .child(div().flex_none().size(px(6.)).rounded(px(3.)).bg(palette.status_failed))
                .child("Failed"),
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            (link.open)(Tab::Setup, window, cx);
        })
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx));
    Some(chip.into_any_element())
}

/// The Verifying chip's arc: a running session's spinner (`sidebar_marks`). In the sidebar's list it turns over the
/// list, so its frames never draw the sidebar again; anywhere else it turns in place. A plain icon stood still.
fn verifying_mark(id: &str, palette: Palette) -> AnyElement {
    use crate::code::Status;
    super::sidebar_marks::still(id, Status::Running, palette)
        .unwrap_or_else(|| super::sidebar_marks::moving(id, Status::Running, palette))
}

/// Whether the project has a setup of its own to show a status for: one saved, or one the Gateway checked. A project
/// with none runs each repository's own setup, if any, and needs nothing more.
pub(super) fn has_setup(setup: &Setup) -> bool {
    setup.current_version.is_some() || setup.status.is_some_and(|status| status != SetupStatus::Unknown)
}

/// The chip's debug name, for tests.
fn chip_key(status: SetupStatus) -> &'static str {
    match status {
        SetupStatus::Ok => "ready",
        SetupStatus::Unknown => "not-checked",
        SetupStatus::Verifying => "verifying",
        SetupStatus::Failed => "failed",
    }
}

/// What a chip's hover says (board CHIP-TIP).
pub(super) fn chip_tip(setup: &Setup) -> SharedString {
    let current = setup.current_version.map(|version| format!("version {version}"));
    let kept = setup
        .verified_version
        .filter(|verified| Some(*verified) != setup.current_version)
        .map(|verified| format!(" Cloud sessions use version {verified}."));
    let line = match setup.status {
        Some(SetupStatus::Ok) => "New cloud sessions start set up.".to_string(),
        Some(SetupStatus::Unknown) | None => "The saved setup isn't checked yet.".to_string(),
        Some(SetupStatus::Verifying) => format!("Checking {}.", current.unwrap_or_else(|| "the setup".into())),
        Some(SetupStatus::Failed) => {
            let step = setup
                .failed_step
                .as_deref()
                .map(|step| format!(" at {step}"))
                .unwrap_or_default();
            format!(
                "Setup {} failed{step}.{}",
                current.unwrap_or_default(),
                kept.unwrap_or_default()
            )
            .replace("Setup  failed", "Setup failed")
        }
    };
    format!("{line} Click to open Setup.").into()
}

/// The quiet line under unavailable parts: an info icon and muted text, no button, as the team sessions' line. A menu
/// is too narrow for the setup line's card, which puts its icon on a row of its own there.
fn note(key: &'static str, line: SharedString, palette: Palette) -> impl IntoElement {
    h_flex()
        .debug_selector(move || key.into())
        .items_start()
        .gap(px(8.))
        .px(px(10.))
        .pt(px(4.))
        .pb(px(6.))
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(palette.muted)
        .child(
            div()
                .flex_none()
                .pt(px(1.5))
                .child(Icon::new(Lucide::Info).size(px(14.)).text_color(palette.icon)),
        )
        .child(div().flex_1().min_w(px(0.)).child(line))
}

/// Drawn, greyed and inert. Pass an element with no hover style: GPUI allows one per element.
fn unavailable(element: Stateful<Div>) -> Stateful<Div> {
    element.opacity(UNAVAILABLE).cursor_default()
}

#[cfg(test)]
#[path = "projects_mode_tests.rs"]
mod tests;
