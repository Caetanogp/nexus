//! The Assistant's *Runs on* chip (brand v5): where its runtime sits now, beside the Auto chip, and the machine picker
//! on a click, as Nexus UI's `runs-on-chip.tsx` draws them. One value for every conversation: Settings › Assistant
//! (Nexus UI's page, `contact_card.rs`'s `SETTINGS_WEB`) shows and changes the same one. The reads and the words are
//! `nexus_desktop_core::agent_runs_on`'s.
//!
//! Nothing is drawn until the value is read, or while Gateway or the agent API has no route for it (404), or on a
//! failed read. The chat still sends. A place the organization's limit rules out stays in the list, dimmed.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::AgentPage;
use super::composer::popover;
use crate::assistant_views::call;
use crate::palette::Palette;
use nexus_desktop_core::agent_runs_on::{self as words, Place, Read, RunsOnView};
use nexus_desktop_models::agent::Call;

/// The chip's state.
#[derive(Default)]
pub struct RunsOnChip {
    /// None while unread, off or failed: no chip.
    pub view: Option<RunsOnView>,
    pub open: bool,
    saving: bool,
    /// The last save's failure, shown in the open picker until the next pick or close.
    pub failure: Option<&'static str>,
    _read: Option<Task<()>>,
    _save: Option<Task<()>>,
}

impl AgentPage {
    /// Reads where the Assistant runs once the page opens.
    pub(super) fn load_runs_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.runs_on._read = Some(call(&self.ctx, Call::RunsOn, window, cx, |page, reply, _, _| {
            if let Read::Ok(view) = words::runs_on_read(reply.status, reply.body.as_ref()) {
                page.runs_on.view = Some(view);
            }
        }));
    }

    /// Opens or closes the picker; the model picker closes, so one menu is open at a time.
    pub(super) fn toggle_runs_on(&mut self, cx: &mut Context<Self>) {
        self.runs_on.open = !self.runs_on.open;
        self.runs_on.failure = None;
        if self.runs_on.open {
            self.boxed.model_open = false;
        }
        cx.notify();
    }

    /// Saves a place from the picker. The chip shows it once saved; a refusal or a failure stays in the open picker.
    fn choose_place(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &self.runs_on.view else {
            return;
        };
        if self.runs_on.saving || !view.allows(place) {
            return;
        }
        if view.runs_on == place {
            self.runs_on.open = false;
            return cx.notify();
        }
        self.runs_on.saving = true;
        self.runs_on.failure = None;
        self.runs_on._save = Some(call(
            &self.ctx,
            Call::save_runs_on(place),
            window,
            cx,
            |page, reply, _, _| {
                page.runs_on.saving = false;
                match words::runs_on_read(reply.status, reply.body.as_ref()) {
                    Read::Ok(view) => {
                        page.runs_on.view = Some(view);
                        page.runs_on.open = false;
                    }
                    _ => page.runs_on.failure = Some(words::failure_line(reply.status)),
                }
            },
        ));
        cx.notify();
    }

    /// The chip and its picker; None while there is no view.
    pub(super) fn runs_on_chip(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let view = self.runs_on.view.as_ref()?;
        let open = self.runs_on.open;
        let chip = h_flex()
            .id("agent-runs-on")
            .h(px(26.))
            .pl(px(10.))
            .pr(px(6.))
            .gap(px(4.))
            .rounded_full()
            .border_1()
            .border_color(palette.border)
            .text_size(px(12.5))
            .text_color(if open { palette.strong } else { palette.muted })
            .cursor_pointer()
            .when(open, |chip| chip.bg(palette.hover))
            .hover(|style| style.bg(palette.hover))
            .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new(words::RUNS_ON_LABEL).build(window, cx))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_runs_on(cx)))
            .child(view.runs_on.label())
            .child(
                gpui_kit::component::Icon::new(gpui_kit::assets::IconName::ChevronDown)
                    .size(px(12.))
                    .text_color(palette.muted),
            );
        let quiet = super::quiet_ink(palette);
        let line = |text: &'static str, color| {
            div()
                .px(px(8.))
                .py(px(6.))
                .text_size(px(11.5))
                .text_color(color)
                .child(text)
        };
        let mut picker = v_flex().id("agent-runs-on-menu").w(px(300.)).child(
            div()
                .px(px(8.))
                .pt(px(6.))
                .pb(px(2.))
                .text_size(px(11.))
                .text_color(quiet)
                .child(words::RUNS_ON_LABEL),
        );
        for place in Place::ALL {
            picker = picker.child(place_row(place, view, self.runs_on.saving, palette, cx));
        }
        if let Some(notice) = view.notice() {
            picker = picker.child(line(notice, quiet));
        }
        if let Some(failure) = self.runs_on.failure {
            picker = picker.child(line(failure, palette.foreground));
        }
        Some(
            div()
                .relative()
                .child(chip)
                .when(open, |host| {
                    host.child(popover("agent-runs-on-pop", picker, palette).left_0())
                })
                .into_any_element(),
        )
    }
}

/// One place: its name, marked when in force, and its line; dimmed and inert when the limit rules it out.
fn place_row(
    place: Place,
    view: &RunsOnView,
    busy: bool,
    palette: Palette,
    cx: &mut Context<AgentPage>,
) -> Stateful<Div> {
    let allowed = view.allows(place);
    let label = if view.runs_on == place {
        format!("{} ·", place.label())
    } else {
        place.label().to_string()
    };
    v_flex()
        .id(ElementId::NamedInteger("agent-runs-on-row".into(), place as u64))
        .px(px(8.))
        .py(px(7.))
        .gap(px(2.))
        .rounded(px(8.))
        .when(!allowed, |row| row.opacity(0.5))
        .when(allowed && !busy, |row| {
            row.cursor_pointer()
                .hover(|style| style.bg(palette.menu_hover))
                .on_click(cx.listener(move |this, _, window, cx| this.choose_place(place, window, cx)))
        })
        .child(div().text_size(px(13.)).text_color(palette.foreground).child(label))
        .child(
            div()
                .text_size(px(11.5))
                .text_color(super::quiet_ink(palette))
                .child(if allowed { place.note() } else { words::NOT_ALLOWED }),
        )
}

/// What the workspace's tests read and press (`workspace/assistant_thread_tests.rs`).
#[cfg(any(test, feature = "test-support"))]
impl AgentPage {
    /// The chip's word, or None while there is no chip.
    pub fn runs_on_label(&self) -> Option<&'static str> {
        Some(self.runs_on.view.as_ref()?.runs_on.label())
    }

    /// The open picker's failure line.
    pub fn runs_on_failure(&self) -> Option<&'static str> {
        self.runs_on.failure
    }

    /// Opens the picker and picks a place, as a click does.
    pub fn pick_place(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        if !self.runs_on.open {
            self.toggle_runs_on(cx);
        }
        self.choose_place(place, window, cx);
    }
}
