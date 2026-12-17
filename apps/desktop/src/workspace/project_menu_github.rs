//! The project menu's GitHub section when it has no repositories to list: still reading them, GitHub not connected
//! (Connect starts personal OAuth), or a real failure (the red ✕ and Try again).

use std::collections::BTreeSet;
use std::time::Duration;

use futures::future::{Either, select};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{Workspace, glyph};
use crate::gateway::Verb;
use crate::gateway::account::AccountGateway;
use crate::pages::{CloudRevision, PageId};
use crate::palette::Palette;
use crate::setup::{Fix, SetupLine, Tone};
use crate::workspace::overlay::OverlaySlot;

/// What the GitHub section shows in place of its repositories.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum GitHubNote {
    Reading,
    NotConnected,
    Failed(SharedString),
}

/// The note for the repositories' read: None once they are listed, or when this build runs no cloud.
pub(super) fn github_note(read: Option<Result<(), SharedString>>, cloud: bool) -> Option<GitHubNote> {
    match read {
        None if cloud => Some(GitHubNote::Reading),
        None | Some(Ok(())) => None,
        Some(Err(error)) if error.as_ref() == crate::cloud::GITHUB_NOT_CONNECTED => Some(GitHubNote::NotConnected),
        Some(Err(error)) => Some(GitHubNote::Failed(error)),
    }
}

const GITHUB: &str = "github";
const EVERY: Duration = Duration::from_secs(3);
const LIMIT: Duration = Duration::from_secs(300);

enum Outcome {
    Stopped,
    ShowCard,
    Connected,
}

/// A missing or malformed list is not an empty baseline. The normal list parser skips non-object rows.
async fn personal_ids(gateway: &AccountGateway) -> Option<BTreeSet<String>> {
    let answer = gateway
        .request(Verb::Get, nexus_client::connectors::CONNECTIONS.into(), None)
        .await
        .ok()?;
    let rows = answer.get("connections")?.as_array()?;
    let connections: nexus_client::connectors::Connections = nexus_client::connectors::read(&answer);
    (connections.connections.len() == rows.len())
        .then(|| nexus_cloud::desktop::gateway::own_github_account_ids(&connections))
}

async fn sign_in(
    gateway: &AccountGateway,
    live: impl Fn(&AsyncWindowContext) -> bool,
    cx: &mut AsyncWindowContext,
) -> Outcome {
    if !live(cx) {
        return Outcome::Stopped;
    }
    let Some(before) = personal_ids(gateway).await else {
        return Outcome::Stopped;
    };
    if !live(cx) {
        return Outcome::Stopped;
    }
    let start = crate::pages::oauth_request(gateway, GITHUB, "user").await;
    let Ok(url) = crate::pages::authorize_url(start) else {
        return Outcome::ShowCard;
    };
    if crate::external_link::checked(&url, &["https"]).is_err() {
        return Outcome::ShowCard;
    }
    if !live(cx) || cx.update(|_, cx| crate::external_link::open(&url, cx)).is_err() {
        return Outcome::Stopped;
    }
    loop {
        cx.background_executor().timer(crate::wakeups::pace(EVERY, cx)).await;
        if !live(cx) {
            return Outcome::Stopped;
        }
        if let Some(ids) = personal_ids(gateway).await
            && !ids.is_subset(&before)
        {
            return Outcome::Connected;
        }
    }
}

impl Workspace {
    /// All Connect actions share one browser and one wait. Dropping the task cancels outstanding requests.
    pub(super) fn open_github_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cloud_ui.github_wait.is_some() {
            return;
        }
        let (Some(gateway), Some(owner)) = (self.account_gateway(), self.cloud_identity(cx)) else {
            return;
        };
        let revision = CloudRevision::next();
        let dialog = self.groups.new_project.as_ref().map(|(dialog, _)| dialog.entity_id());
        let deadline = cx.background_executor().timer(LIMIT);
        let task = cx.spawn_in(window, async move |this, cx| {
            let active = |w: &Workspace| w.cloud_ui.github_wait.as_ref().is_some_and(|(id, _)| *id == revision);
            let current = |w: &Workspace, cx: &App| gateway.current() && w.cloud_identity(cx).as_ref() == Some(&owner);
            let outcome = {
                let live =
                    |cx: &AsyncWindowContext| this.read_with(cx, |w, cx| active(w) && current(w, cx)).unwrap_or(false);
                let attempt = sign_in(&gateway, live, cx);
                // Include slow requests and unfocused windows in the same elapsed time limit.
                match select(deadline, Box::pin(attempt)).await {
                    Either::Left(_) => Outcome::Stopped,
                    Either::Right((result, _)) => result,
                }
            };
            let _ = this.update_in(cx, |w, window, cx| {
                if !active(w) {
                    return;
                }
                w.cloud_ui.github_wait = None;
                w.github_wait_changed(cx);
                if !current(w, cx) {
                    return;
                }
                match outcome {
                    Outcome::Connected => {
                        w.load_cloud_repos(window, cx);
                        w.load_cloud_account(window, cx);
                    }
                    Outcome::ShowCard => w.open_github_card(dialog, window, cx),
                    Outcome::Stopped => {}
                }
            });
        });
        self.cloud_ui.github_wait = Some((revision, task));
        self.github_wait_changed(cx);
    }

    fn github_wait_changed(&self, cx: &mut Context<Self>) {
        if let Some((dialog, _)) = &self.groups.new_project {
            dialog.update(cx, |dialog, cx| {
                dialog.github_waiting = self.cloud_ui.github_wait.is_some();
                cx.notify();
            });
        }
        cx.notify();
    }

    /// A refusal opens the connector card, never behind a modal or at the expense of a different project.
    fn open_github_card(&mut self, from: Option<EntityId>, window: &mut Window, cx: &mut Context<Self>) {
        if self.groups.new_project.as_ref().map(|(dialog, _)| dialog.entity_id()) != from {
            return;
        }
        if let Some((dialog, _)) = &self.groups.new_project {
            if !dialog.update(cx, |dialog, cx| dialog.let_go(window, cx)) {
                return;
            }
            self.groups.new_project = None;
            self.agent_create_step(window, cx);
        }
        self.overlay.close_project_menu();
        self.close_project_page(cx);
        let fix = match crate::pages::row_anchor(GITHUB) {
            Some(anchor) => Fix::open_at(PageId::Connectors, anchor),
            None => Fix::open(PageId::Connectors),
        };
        self.run_setup_fix("project:setup-github".into(), fix, window, cx);
    }

    pub(super) fn render_github_note(&self, note: GitHubNote, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        match note {
            GitHubNote::Reading => div()
                .px(px(10.))
                .py(px(6.))
                .text_size(px(12.))
                .text_color(palette.faint)
                .child("Reading your repositories from GitHub…")
                .into_any_element(),
            GitHubNote::NotConnected => self.github_connect_row(palette, cx),
            GitHubNote::Failed(error) => {
                let this = cx.entity().downgrade();
                let again = Fix::act(move |window, cx| {
                    if let Err(error) = this.update(cx, |this, cx| this.load_cloud_repos(window, cx)) {
                        eprintln!("nexus-desktop-gpui: GitHub repositories: {error}");
                    }
                });
                let line = SetupLine::new(
                    "project:github-repos",
                    Lucide::X,
                    "GitHub didn't list your repositories.",
                )
                .tone(Tone::Failed)
                .why(error)
                .fix("Try again", again);
                div()
                    .px(px(4.))
                    .py(px(2.))
                    .child(line.render(&self.fixer(cx), palette, cx))
                    .into_any_element()
            }
        }
    }

    fn github_connect_row(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let waiting = self.cloud_ui.github_wait.is_some();
        h_flex()
            .id("launch-github-connect")
            .w_full()
            .h(px(30.))
            .px(px(10.))
            .gap(px(10.))
            .rounded(px(8.))
            .when(!waiting, |row| {
                row.cursor_pointer()
                    .hover(|style| super::menu_item_hover(style, palette))
            })
            .child(glyph(Lucide::Github, palette.icon).size(px(15.)).flex_none())
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(13.5))
                    .text_color(palette.muted)
                    .child(if waiting {
                        "Waiting for GitHub in your browser…"
                    } else {
                        "GitHub isn't connected"
                    }),
            )
            .when(!waiting, |row| {
                row.child(
                    h_flex()
                        .flex_none()
                        .gap(px(2.))
                        .text_size(px(12.5))
                        .text_color(palette.muted)
                        .child("Connect")
                        .child(glyph(Lucide::ChevronRight, palette.icon).size(px(13.))),
                )
                .on_click(cx.listener(|this, _, window, cx| this.open_github_connection(window, cx)))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn no_github_sign_in_is_a_quiet_row_not_an_error() {
        let missing = Some(Err(SharedString::from(crate::cloud::GITHUB_NOT_CONNECTED)));
        assert_eq!(github_note(missing, true), Some(GitHubNote::NotConnected));
    }

    #[test]
    fn a_real_failure_stays_a_failure() {
        let failed = Some(Err(SharedString::from("GitHub answered 502")));
        assert_eq!(
            github_note(failed, true),
            Some(GitHubNote::Failed("GitHub answered 502".into()))
        );
        assert_eq!(github_note(None, true), Some(GitHubNote::Reading));
        assert_eq!(github_note(None, false), None);
        assert_eq!(github_note(Some(Ok(())), true), None);
    }
}
