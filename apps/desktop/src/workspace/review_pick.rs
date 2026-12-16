//! New session's "Review a pull request", as the Nexus app's (`new-session.tsx`'s `PullRequestList`): the workspace menu's
//! third choice checks someone's pull request out in the reviews folder. Picked, the menu lists the repository's open
//! pull requests (`wb_pull_requests`, the GitHub or GitLab CLI), searchable by title, author and branch. A typed or
//! pasted number or link works too (`nexus_workbench::pull_link`), and a link for another repository says so. The
//! session starts with `WorktreeArgs::review`.

use crate::workspace::overlay::OverlaySlot;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::git::PullRequestInfo;
use nexus_workbench::pull_link::{repo_of_pull, repo_of_remote};
use nexus_workbench::source_host::Host;
use serde_json::json;

use super::Workspace;
use super::code_dock::menu_row;
use crate::palette::Palette;
pub(super) use nexus_desktop_new_session::review_pick::{ReviewPick, matches};

/// Where a project's pull requests live, by its remotes, as the git panel names them: GitLab's merge requests, else
/// GitHub's pull requests.
pub(super) fn host_of(remotes: &[String]) -> Host {
    match super::code_title::git_panel::request_word(remotes) {
        "merge request" => Host::GitLab,
        _ => Host::GitHub,
    }
}

impl Workspace {
    fn review_repo(&self) -> Option<String> {
        self.code_form
            .project
            .as_ref()
            .and_then(|id| self.projects.iter().find(|project| &project.id == id))
            .and_then(|project| project.remotes.iter().find_map(|remote| repo_of_remote(remote)))
    }

    /// The picked project's host.
    pub(super) fn review_host(&self) -> Host {
        self.code_form
            .project
            .as_ref()
            .and_then(|id| self.projects.iter().find(|project| &project.id == id))
            .map_or(Host::GitHub, |project| host_of(&project.remotes))
    }

    /// "Review a pull request" picked in the workspace menu: the menu stays open on the list, read for this project.
    pub(super) fn choose_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.code_form.worktree = false;
        self.code_form.review.on = true;
        let review = &mut self.code_form.review;
        if review.input.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search, or paste a number or link"));
            let subscription = cx.subscribe_in(
                &input,
                window,
                |this, state, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        this.code_form.review.query = state.read(cx).value().to_string();
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        let pulls = match &this.code_form.review.pulls {
                            Some(Ok(pulls)) => pulls.as_slice(),
                            _ => &[],
                        };
                        let (typed, _, shown) =
                            matches(pulls, &this.code_form.review.query, this.review_repo().as_deref());
                        if let Some(number) = typed.or_else(|| shown.first().map(|pull| pull.number)) {
                            this.pick_review(number, window, cx);
                        }
                    }
                    _ => {}
                },
            );
            review.input = Some((input, subscription));
        }
        if let Some((input, _)) = &review.input {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
        self.read_pulls(cx);
        cx.notify();
    }

    /// The project's open pull requests, read once per project.
    fn read_pulls(&mut self, cx: &mut Context<Self>) {
        let Some(project) = self.code_form.project.clone() else {
            return;
        };
        if self.code_form.review.project.as_ref() == Some(&project) && self.code_form.review.pulls.is_some() {
            return;
        }
        let Some(runs) = self.runs(&project) else {
            self.code_form.review.pulls = Some(Err("The Nexus app runs the sessions: review from there.".into()));
            return;
        };
        self.code_form.review.project = Some(project.clone());
        self.code_form.review.pulls = None;
        let read = runs.call("wb_pull_requests", json!({ "projectId": project }));
        self.code_form.review.read = Some(cx.spawn(async move |this, cx| {
            let result = read
                .await
                .unwrap_or_else(|_| Err("The read was lost.".into()))
                .and_then(|value| serde_json::from_value::<Vec<PullRequestInfo>>(value).map_err(|e| e.to_string()));
            let _ = this.update(cx, |this, cx| {
                if this.code_form.review.project.as_ref() == Some(&project) {
                    this.code_form.review.pulls = Some(result);
                    cx.notify();
                }
            });
        }));
    }

    /// A pull request picked: the menu closes, and an empty first message becomes the obvious ask.
    fn pick_review(&mut self, number: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.code_form.review.number = Some(number);
        self.overlay.close_launch_menu();
        if self.composer.state(cx).empty {
            self.composer
                .text
                .update(cx, |state, cx| state.set_value("Review this pull request", window, cx));
            self.composer.edit(cx, |composer, _| composer.empty = false);
        }
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// The list under the workspace menu's choices while "Review a pull request" is picked.
    pub(super) fn render_review_list(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let review = &self.code_form.review;
        let host = self.review_host();
        let request = host.request();
        let note = |text: String| {
            div()
                .px(px(10.))
                .py(px(6.))
                .text_size(px(12.5))
                .text_color(palette.muted)
                .child(text)
        };
        let field = h_flex()
            .mx(px(4.))
            .my(px(4.))
            .h(px(30.))
            .px(px(8.))
            .gap(px(6.))
            .rounded(px(8.))
            .bg(palette.hover)
            .text_size(px(13.))
            .child(super::glyph(gpui_kit::assets::IconName::Search, palette.faint).size(px(14.)))
            .child(
                div().flex_1().min_w(px(0.)).children(
                    review
                        .input
                        .as_ref()
                        .map(|(input, _)| Input::new(input).appearance(false)),
                ),
            );
        let mut list = v_flex().id("launch-review-list").max_h(px(280.)).overflow_y_scroll();
        let pulls: &[PullRequestInfo] = match &review.pulls {
            Some(Ok(pulls)) => pulls,
            _ => &[],
        };
        let (typed, other_repo, shown) = matches(pulls, &review.query, self.review_repo().as_deref());
        let listed = typed.is_some_and(|typed| shown.iter().any(|pull| pull.number == typed));
        if let Some(typed) = typed.filter(|_| !listed) {
            let reference = host.reference(typed);
            list = list.child(
                menu_row(
                    "launch-review-typed",
                    format!("Review {reference}").into(),
                    None,
                    review.number == Some(typed),
                    palette,
                )
                .on_click(cx.listener(move |this, _, window, cx| this.pick_review(typed, window, cx))),
            );
        }
        if other_repo {
            let repo = pulls
                .first()
                .and_then(|pull| repo_of_pull(&pull.url))
                .unwrap_or_default();
            list = list.child(note(format!(
                "That link is for another repository ({repo} is this project's)."
            )));
        }
        match &review.pulls {
            None => list = list.child(note(format!("Finding open {request}s…"))),
            Some(Err(error)) => list = list.child(note(error.clone()).text_color(palette.destructive)),
            Some(Ok(pulls)) if pulls.is_empty() && typed.is_none() => {
                list = list.child(note(format!("No open {request}s")))
            }
            Some(Ok(_)) if shown.is_empty() && typed.is_none() => {
                list = list.child(note("No match. Paste its number or link.".into()))
            }
            Some(Ok(_)) => {}
        }
        for pull in shown {
            let number = pull.number;
            list = list.child(
                menu_row(
                    SharedString::from(format!("launch-review-{number}")),
                    format!("{} {}", pull.host.reference(number), pull.title).into(),
                    Some(format!("{} · {}", pull.author, pull.head).into()),
                    review.number == Some(number),
                    palette,
                )
                .on_click(cx.listener(move |this, _, window, cx| this.pick_review(number, window, cx))),
            );
        }
        v_flex()
            .border_t_1()
            .border_color(palette.border)
            .mt(px(4.))
            .pt(px(4.))
            .child(field)
            .child(list)
            .into_any_element()
    }
}
