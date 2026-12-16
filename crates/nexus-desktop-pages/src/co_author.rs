//! "Credit Nexus as co-author" (Settings › This computer › App): whether commits made in Nexus sessions end with a
//! `Co-authored-by` line for Nexus. On by default. It is the person's global git config
//! (`hook.nexus-commit-trailer.enabled`, `nexus_client::commit_trailer`), not a setting of the app, so the CLI, the
//! terminals and every agent follow it, and this build may change it while the other app owns the settings.

use std::time::{Duration, Instant};

use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::commit_trailer;

use super::desktop_app::off_thread;
use super::{palette, ui};

/// What the switch says.
const DETAIL: &str = "Adds a Co-authored-by: Nexus line to commits made in Nexus sessions.";
/// How long a read of git config stands. A render after that reads it again, so a change made with `git config` or
/// in another app shows when the page draws next.
const FRESH: Duration = Duration::from_secs(2);

pub(super) struct CoAuthor {
    /// The saved switch; None until git config is read.
    on: Option<bool>,
    /// When git config was last read; None while a read runs.
    read_at: Option<Instant>,
    saving: bool,
    error: Option<SharedString>,
}

impl CoAuthor {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        let mut co_author = CoAuthor {
            on: None,
            read_at: None,
            saving: false,
            error: None,
        };
        co_author.read(cx);
        co_author
    }

    /// Reads the switch from git config again. A save in progress wins: its own read comes after it.
    fn read(&mut self, cx: &mut Context<Self>) {
        self.read_at = None;
        off_thread(cx, commit_trailer::enabled, |this: &mut CoAuthor, on, _| {
            this.read_at = Some(Instant::now());
            if !this.saving {
                this.on = Some(on);
            }
        });
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        let Some(on) = self.on.map(|on| !on) else {
            return;
        };
        if self.saving {
            return;
        }
        self.saving = true;
        self.error = None;
        off_thread(
            cx,
            move || commit_trailer::set_enabled(on).map(|()| commit_trailer::enabled()),
            |this: &mut CoAuthor, saved, _| {
                this.saving = false;
                match saved {
                    Ok(on) => this.on = Some(on),
                    Err(error) => this.error = Some(format!("Could not change your git config: {error}").into()),
                }
            },
        );
        cx.notify();
    }
}

impl Render for CoAuthor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.saving && self.read_at.is_some_and(|at| at.elapsed() > FRESH) {
            self.read(cx);
        }
        let palette = palette(cx);
        let locked = self.on.is_none() || self.saving;
        let switch = ui::switch("app-co-author", self.on.unwrap_or(true), locked, palette);
        let control = if locked {
            switch.into_any_element()
        } else {
            switch
                .on_click(cx.listener(|this, _, _, cx| this.toggle(cx)))
                .into_any_element()
        };
        v_flex()
            .child(ui::setting_row("Credit Nexus as co-author", DETAIL, control, palette))
            .children(
                self.error
                    .clone()
                    .map(|error| ui::error_line(error, palette).px(px(16.)).pb(px(10.))),
            )
    }
}
