//! The "Where new sessions run" row: where a subsession starts for a project with no saved place (design
//! `pag_mqHfFZtupHJu`, board S1). Saved as `subsessions_runs_on`; the save hands it to the workbench with the other
//! subsession settings.
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_task::SpawnBoxed;

use nexus_desktop_core::settings::Settings;
use nexus_desktop_sessions::cloud::CloudAccount;
use nexus_workbench::session_choice::StartPlace;

use super::SubsessionsPage;
use crate::palette::Palette;
use crate::ui;

#[cfg(test)]
#[path = "runs_on_tests.rs"]
mod tests;

const TITLE: &str = "Where new sessions run";
const DETAIL: &str = "With Ask first, this is where the card's chip starts.";

/// One segment of the row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Choice {
    pub place: StartPlace,
    pub label: &'static str,
    pub picked: bool,
    /// A click saves it: not the picked one, not while the page is locked, and not Cloud while Cloud can't start.
    pub clickable: bool,
    /// Cloud while it can't start: greyed, with the reason under the row.
    pub greyed: bool,
}

/// The three segments, from the saved place, whether Cloud can start and whether the page is locked.
pub(super) fn choices(picked: StartPlace, cloud_closed: bool, locked: bool) -> [Choice; 3] {
    [
        (StartPlace::Local, "This computer"),
        (StartPlace::Cloud, "Cloud"),
        (StartPlace::Agent, "Where the agent asks"),
    ]
    .map(|(place, label)| {
        let greyed = cloud_closed && place == StartPlace::Cloud;
        Choice {
            place,
            label,
            picked: picked == place,
            clickable: !locked && !greyed && picked != place,
            greyed,
        }
    })
}

/// Why Cloud is greyed: Gateway's reason (`CloudAccount.availability`) in the words Settings › Cloud uses. None while
/// cloud machines are available.
pub(super) fn cloud_closed(available: bool, reason: Option<&str>) -> Option<&'static str> {
    (!available).then(|| nexus_desktop_sessions::cloud::words::unavailable_line(reason))
}

/// The change one pick saves.
pub(super) fn save_place(place: StartPlace) -> impl FnOnce(&mut Settings) + Send + 'static {
    move |settings| settings.subsessions_runs_on = Some(place)
}

impl SubsessionsPage {
    /// Reads whether the account can start cloud machines, so the row can grey Cloud. No cloud here: Cloud stays open.
    pub(super) fn read_cloud(&mut self, cx: &mut Context<Self>) {
        let Some(cloud) = nexus_desktop_sessions::cloud::get() else {
            return;
        };
        let (answer, answered) = futures::channel::oneshot::channel();
        crate::code_run::runtime().spawn_boxed(async move {
            let _ = answer.send(cloud.account().await);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(CloudAccount { availability, .. }) = answered.await {
                this.update(cx, |this, cx| {
                    this.cloud_closed = cloud_closed(availability.available, availability.reason.as_deref());
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// The row, and Cloud's reason under it while Cloud can't start.
    pub(super) fn runs_on_rows(&self, palette: Palette, cx: &mut Context<Self>) -> [Option<AnyElement>; 2] {
        let picked = self.settings.subsessions().runs_on;
        let control = ui::tabs(palette).children(choices(picked, self.cloud_closed.is_some(), self.locked()).map(
            |choice| {
                ui::tab(
                    SharedString::from(format!("subsessions-runs-on-{:?}", choice.place)),
                    choice.label,
                    choice.picked,
                    palette,
                )
                .when(choice.greyed, |tab| {
                    tab.cursor_default()
                        .text_color(palette.faint)
                        .hover(|style| style.text_color(palette.faint))
                })
                .when(choice.clickable, |tab| {
                    tab.on_click(cx.listener(move |this, _, window, cx| {
                        this.save(save_place(choice.place), window.window_handle(), cx);
                    }))
                })
            },
        ));
        let reason = self.cloud_closed.map(|reason| {
            ui::card_row()
                .child(ui::note(reason, palette).flex_1())
                .into_any_element()
        });
        [
            Some(ui::setting_row(TITLE, DETAIL, control, palette).into_any_element()),
            reason,
        ]
    }
}
