//! The "Free disk" confirmation (board D2) and its run. It asks once, lists what goes and what stays, and then runs
//! each step in turn: the button counts what is freed so far. A step the host refuses, such as a worktree that gained
//! changes meanwhile, is skipped. Board D3's line then says what happened, where the suggestions were.

use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, div, px};
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::format::disk_size;
use nexus_desktop_ui::palette::Palette;

use crate::free_plan::{LineKind, Plan, Step};
use crate::page::ResourcesPage;

/// How long "Stop and free disk…" waits, at most, for a stopped agent to let go of its worktree.
const STOP_WAIT: Duration = Duration::from_secs(10);
const STOP_POLL: Duration = Duration::from_millis(500);

/// The open dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct Freeing {
    pub plan: Plan,
    /// Some while it runs: the bytes freed so far.
    pub freed: Option<u64>,
}

/// What the last run did, for board D3's line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Freed {
    pub bytes: u64,
    pub skipped: usize,
}

impl ResourcesPage {
    /// Ask before running `plan`. An empty plan asks nothing.
    pub(crate) fn ask_to_free(&mut self, plan: Plan, cx: &mut Context<Self>) {
        if plan.is_empty() || self.freeing.as_ref().is_some_and(|freeing| freeing.freed.is_some()) {
            return;
        }
        self.freeing = Some(Freeing { plan, freed: None });
        self.sessions_ui.menu = None;
        self.disk_ui.menu = None;
        cx.notify();
    }

    /// Cancel or Esc: only before it runs.
    pub(crate) fn cancel_free(&mut self, cx: &mut Context<Self>) {
        if self.freeing.as_ref().is_some_and(|freeing| freeing.freed.is_none()) {
            self.freeing = None;
            cx.notify();
        }
    }

    /// The primary button or Enter: run each step, then say what was freed.
    pub(crate) fn run_free(&mut self, cx: &mut Context<Self>) {
        let Some(freeing) = &mut self.freeing else { return };
        if freeing.freed.is_some() {
            return;
        }
        freeing.freed = Some(0);
        let steps = freeing.plan.steps.clone();
        for step in &steps {
            if let Step::Remove { stop: Some(id), .. } = step {
                self.host.stop(id, cx);
            }
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            let mut freed = Freed { bytes: 0, skipped: 0 };
            let mut removed = Vec::new();
            for step in steps {
                let removed_before = removed.len();
                let done = match &step {
                    Step::Clear { path, .. } => {
                        let Ok(reply) = this.update(cx, |this, cx| this.host.clear_output(path.clone(), cx)) else {
                            return;
                        };
                        match reply.await {
                            Ok(Ok(bytes)) => {
                                crate::disk_scan::forget(path);
                                freed.bytes += bytes;
                                true
                            }
                            _ => false,
                        }
                    }
                    Step::Remove { listed, bytes, stop } => {
                        // A stopped agent lets go of its worktree a moment later: try again until it does.
                        let tries = if stop.is_some() {
                            STOP_WAIT.as_millis() / STOP_POLL.as_millis()
                        } else {
                            1
                        };
                        let mut done = false;
                        for attempt in 0..tries {
                            if attempt > 0 {
                                cx.background_executor().timer(STOP_POLL).await;
                            }
                            let Ok(reply) = this.update(cx, |this, cx| this.host.remove_worktree(listed.clone(), cx))
                            else {
                                return;
                            };
                            if let Ok(Ok(())) = reply.await {
                                done = true;
                                break;
                            }
                        }
                        if done {
                            crate::disk_scan::forget(&listed.path);
                            removed.push(listed.path.clone());
                            freed.bytes += bytes;
                        }
                        done
                    }
                };
                if !done {
                    freed.skipped += 1;
                }
                let so_far = freed.bytes;
                let gone: Vec<String> = removed[removed_before..].to_vec();
                let Ok(()) = this.update(cx, |this, cx| {
                    if let Some(freeing) = &mut this.freeing {
                        freeing.freed = Some(so_far);
                    }
                    // A removed worktree leaves the list now, so the rows fade and fold one by one (board D3).
                    if !gone.is_empty() {
                        this.disk.update(cx, |disk, cx| disk.drop_rows(&gone, cx));
                    }
                    cx.notify();
                }) else {
                    return;
                };
            }
            this.update(cx, |this, cx| {
                this.disk.update(cx, |disk, cx| disk.drop_rows(&removed, cx));
                this.freeing = None;
                this.freed = Some(freed);
                this.rescan(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The dialog over the page, when one is open.
    pub(crate) fn render_free_dialog(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let freeing = self.freeing.as_ref()?;
        let plan = &freeing.plan;
        let running = freeing.freed.is_some();
        let dialog =
            v_flex()
                .id("resources-free-dialog")
                .debug_selector(|| "resources-free-dialog".into())
                .occlude()
                .w(px(460.))
                .p(px(24.))
                .gap(px(12.))
                .rounded(px(12.))
                .bg(palette.pop)
                .border_1()
                .border_color(palette.border)
                .child(
                    div()
                        .text_size(px(16.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.strong)
                        .child(plan.title()),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .line_height(px(18.))
                        .text_color(palette.muted)
                        .child(plan.promise()),
                )
                .child(
                    v_flex()
                        .py(px(4.))
                        .border_t_1()
                        .border_b_1()
                        .border_color(palette.border)
                        .children(plan.lines.iter().map(|line| {
                            h_flex()
                                .items_start()
                                .py(px(8.))
                                .gap(px(10.))
                                .text_size(px(13.))
                                .child(glyph(line_icon(line.kind), palette.icon))
                                .child(v_flex().flex_1().min_w(px(0.)).child(line.text.clone()).when_some(
                                    line.sub,
                                    |text, sub| {
                                        text.child(div().text_size(px(12.)).text_color(palette.faint).child(sub))
                                    },
                                ))
                                .child(div().text_size(px(12.5)).child(disk_size(line.bytes)))
                        }))
                        .when_some(plan.kept.clone(), |list, kept| {
                            list.child(
                                h_flex()
                                    .py(px(8.))
                                    .gap(px(10.))
                                    .text_size(px(12.5))
                                    .text_color(palette.muted)
                                    .child(glyph(Lucide::Lock, palette.icon))
                                    .child(kept),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .justify_end()
                        .gap(px(8.))
                        .when(!running, |foot| {
                            foot.child(
                                dialog_button("resources-free-cancel", "Cancel".into(), false, palette)
                                    .on_click(cx.listener(|this, _, _, cx| this.cancel_free(cx))),
                            )
                        })
                        .child(
                            dialog_button("resources-free-confirm", plan.button(freeing.freed), true, palette)
                                .when(running, |button| button.opacity(0.7))
                                .on_click(cx.listener(|this, _, _, cx| this.run_free(cx))),
                        ),
                );
        Some(
            div()
                .id("resources-free-scrim")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(palette.background.opacity(0.6))
                .occlude()
                .on_click(cx.listener(|this, _, _, cx| this.cancel_free(cx)))
                .child(dialog.on_click(|_, _, cx| cx.stop_propagation()))
                .into_any_element(),
        )
    }
}

pub(crate) fn line_icon(kind: LineKind) -> Lucide {
    match kind {
        LineKind::Clear => Lucide::BrushCleaning,
        LineKind::Archived => Lucide::Archive,
        LineKind::Orphans => Lucide::Folder,
        LineKind::Remove => Lucide::Trash,
    }
}

/// The dialog's buttons: the primary is filled, Cancel is quiet.
fn dialog_button(
    id: &'static str,
    label: String,
    primary: bool,
    palette: Palette,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    h_flex()
        .id(id)
        .debug_selector(move || id.to_string())
        .h(px(30.))
        .px(px(14.))
        .rounded_full()
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .when(primary, |button| {
            button.bg(palette.primary).text_color(palette.primary_foreground)
        })
        .when(!primary, |button| {
            button.text_color(palette.muted).hover(|style| style.bg(palette.hover))
        })
        .child(label)
}
