//! The Resources page (boards M1, S1 and D1's frame): its head ("Resources", This computer, ✕), its two tabs with
//! their counts, and the tab's body. It owns the sampler and the disk scan, so closing the page stops both.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement, Render, SharedString,
    Subscription, Task, Window, div, px, transparent_black,
};
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::palette::Palette;
use nexus_workbench::idle_hold::Hold;

use crate::disk_scan::DiskScan;
use crate::host::{ResourcesHost, SessionRow};
use crate::sampling::{Sampling, SamplingEvent};
use crate::status::{LoadStatus, StatusAction, count_element, status_body};

/// The page's side padding.
pub const GUTTER: f32 = 28.;
/// How often the page asks why loaded sessions stay loaded.
const HOLDS_EVERY: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Sessions,
    Disk,
}

pub struct ResourcesPage {
    pub(crate) host: Rc<dyn ResourcesHost>,
    pub(crate) tab: Tab,
    pub(crate) sampling: Entity<Sampling>,
    pub(crate) disk: Entity<DiskScan>,
    /// Why each live session stays loaded, by id.
    pub(crate) holds: HashMap<String, Hold>,
    /// The sessions as last read from the host.
    pub(crate) listed_sessions: Vec<SessionRow>,
    /// The same rows with `live` from what this page sees: a turn runs, or the sampler found the session's processes
    /// (`session_rules::running`). Computed again with each sample.
    pub(crate) sessions: Vec<SessionRow>,
    /// The host's session list has been read: an empty list is then "no sessions", not "still reading".
    pub(crate) sessions_read: bool,
    /// The first idle-holds answer came: a loaded row without a hold is then plain "Loaded".
    pub(crate) holds_read: bool,
    /// Why the sampler stopped, as its `Failed` event said.
    pub(crate) sampling_failed: Option<String>,
    /// How many times the page drew: a test checks that a frame does no list work.
    pub(crate) renders: usize,
    /// The Sessions tab's filter, find, sort and open menu.
    pub(crate) sessions_ui: crate::sessions_tab::SessionsUi,
    /// The session sheet, when one is open.
    pub(crate) sheet: Option<crate::sheet::Sheet>,
    /// The sheet that just closed, while it slides and fades out.
    pub(crate) sheet_leaving: Option<crate::sheet::Sheet>,
    /// How many times a sheet closed: a close's timer clears `sheet_leaving` only if no later close took its place.
    pub(crate) sheet_leaves: usize,
    /// The sheet's width as the person dragged it, before the page's room holds it (`sheet_rules::sheet_width`).
    pub(crate) sheet_width: f32,
    /// The page's width at its last layout, so the sheet keeps the list its room.
    pub(crate) page_width: std::rc::Rc<std::cell::Cell<f32>>,
    /// The sheet's left edge, for ← and → once it has the keys.
    pub(crate) sheet_edge: FocusHandle,
    /// Saves the width once a drag settles.
    pub(crate) _save_sheet_width: Option<Task<()>>,
    /// Where a settled width goes: the app's settings, or nowhere for a page under test.
    pub(crate) keep_sheet_width: Option<fn(f32)>,
    /// The bulk bar's last selection, while the bar fades out.
    pub(crate) bar_leaving: Option<crate::selection::Selection>,
    /// The sheet's commands that stopped, by group, while they fade and fold. The sheet draws from `&self`.
    pub(crate) sheet_items: crate::sheet::SheetItems,
    /// The Disk tab's sort, menus and picked worktrees.
    pub(crate) disk_ui: crate::disk_tab::DiskUi,
    /// The "Free disk" confirmation, open or running.
    pub(crate) freeing: Option<crate::free_dialog::Freeing>,
    /// What the last run freed, for the line where the suggestions were.
    pub(crate) freed: Option<crate::free_dialog::Freed>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
    _holds: Option<Task<()>>,
    _list: Option<Task<()>>,
}

impl ResourcesPage {
    /// The page, sampling from now on.
    pub fn new(host: Rc<dyn ResourcesHost>, tab: Tab, cx: &mut Context<Self>) -> Self {
        let sampling = Sampling::shared(cx);
        let disk = cx.new(|_| DiskScan::new());
        let mut page = Self::with(host, tab, sampling, disk, cx);
        page.keep_sheet_width = Some(nexus_desktop_services::paths::save_resources_sheet_width);
        // The width the person last dragged the sheet to: a file read, so off the UI thread.
        cx.spawn(async move |this, cx| {
            let stored = cx
                .background_executor()
                .spawn(async { nexus_desktop_services::paths::resources_sheet_width() })
                .await;
            if let Some(width) = stored {
                this.update(cx, |this, cx| {
                    this.sheet_width = width;
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
        page
    }

    /// The page over a given sampler and disk scan: tests give idle ones with known numbers.
    pub fn with(
        host: Rc<dyn ResourcesHost>,
        tab: Tab,
        sampling: Entity<Sampling>,
        disk: Entity<DiskScan>,
        cx: &mut Context<Self>,
    ) -> Self {
        // The list follows the window's session list, not the samples: a sampler that fails at once (off Linux) or a
        // window still reading its list would otherwise leave it empty.
        let subscriptions = vec![
            cx.subscribe(&sampling, |this, _, event: &SamplingEvent, cx| {
                match event {
                    SamplingEvent::Failed(error) => this.sampling_failed = Some(error.clone()),
                    // The open sheet's numbers are built once per sample, not per frame.
                    SamplingEvent::Sampled => this.sheet_sampled(cx),
                    _ => {}
                }
                this.recompute_sessions(cx);
                cx.notify();
            }),
            cx.observe(&disk, |this, _, cx| {
                this.recompute_sessions(cx);
                cx.notify();
            }),
            host.observe_sessions(cx),
        ];
        let mut this = Self {
            host,
            tab,
            sampling,
            disk,
            holds: HashMap::new(),
            listed_sessions: Vec::new(),
            sessions: Vec::new(),
            sessions_read: false,
            holds_read: false,
            sampling_failed: None,
            renders: 0,
            sessions_ui: Default::default(),
            sheet: None,
            sheet_leaving: None,
            sheet_leaves: 0,
            sheet_width: crate::sheet_rules::SHEET_DEFAULT_W,
            page_width: Default::default(),
            sheet_edge: cx.focus_handle(),
            _save_sheet_width: None,
            keep_sheet_width: None,
            bar_leaving: None,
            sheet_items: Default::default(),
            disk_ui: Default::default(),
            freeing: None,
            freed: None,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
            _holds: None,
            _list: None,
        };
        // The first reads wait until whoever builds the page is done: a host behind an entity (the window's
        // `Workspace`) is mid-update while it opens the page, and reading it then panics.
        let page = cx.weak_entity();
        cx.defer(move |cx| {
            page.update(cx, |this, cx| {
                this.refresh_sessions(cx);
                this.rescan(cx);
            })
            .ok();
        });
        this._holds = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(reply) = this.update(cx, |this, cx| this.host.idle_holds(cx)) else {
                    return;
                };
                // A refused answer is an answer too: the rows stop waiting for a hold that won't come.
                let reply = reply.await.ok().and_then(Result::ok);
                let landed = this.update(cx, |this, cx| {
                    if let Some(holds) = reply {
                        this.holds = holds;
                    }
                    this.holds_read = true;
                    this.recompute_sessions(cx);
                    cx.notify();
                });
                if landed.is_err() {
                    return;
                }
                cx.background_executor()
                    .timer(nexus_desktop_services::wakeups::pace(HOLDS_EVERY, cx))
                    .await;
            }
        }));
        this
    }

    /// Read the sessions again, and tell the sampler each subsession's parent.
    pub fn refresh_sessions(&mut self, cx: &mut Context<Self>) {
        self.listed_sessions = self.host.sessions(cx);
        self.sessions_read = self.host.sessions_loaded(cx);
        let parents: HashMap<String, String> = self
            .listed_sessions
            .iter()
            .filter_map(|row| Some((row.id.clone(), row.parent.clone()?)))
            .collect();
        if *self.sampling.read(cx).parents() != parents {
            self.sampling.update(cx, |sampling, _| sampling.set_parents(parents));
        }
        self.recompute_sessions(cx);
    }

    /// The host says its session list changed: read it again and draw.
    pub fn sessions_changed(&mut self, cx: &mut Context<Self>) {
        self.refresh_sessions(cx);
        cx.notify();
    }

    /// List the worktrees again and measure them. A list that fails shows on the tab, with "Try again".
    pub fn rescan(&mut self, cx: &mut Context<Self>) {
        let reply = self.host.worktrees(cx);
        let roots = self.host.roots(cx);
        self.disk.update(cx, |disk, cx| disk.listing(cx));
        self._list = Some(cx.spawn(async move |this, cx| {
            let listed = match reply.await {
                Ok(listed) => listed,
                Err(_) => Err("the app stopped listing worktrees".to_string()),
            };
            this.update(cx, |this, cx| {
                this.disk.update(cx, |disk, cx| match listed {
                    Ok(listed) => disk.scan(listed, roots, cx),
                    Err(error) => disk.list_failed(error, cx),
                });
            })
            .ok();
        }));
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    pub fn open_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.tab != tab {
            self.tab = tab;
            cx.notify();
        }
    }

    /// The Sessions tab's count: every session that holds something on this computer.
    pub fn session_count(&self) -> usize {
        self.sessions_ui.derived.count
    }

    /// The Disk tab's count: what Nexus uses on this disk, once anything is measured.
    pub fn disk_total(&self, cx: &App) -> Option<u64> {
        let disk = self.disk.read(cx);
        let total = crate::disk_rules::breakdown(disk.rows(), disk.folders()).total();
        (total > 0).then_some(total)
    }

    fn render_head(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .px(px(GUTTER))
            .pt(px(20.))
            .gap(px(12.))
            .child(
                div()
                    .flex_none()
                    .text_size(px(20.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.strong)
                    .child("Resources"),
            )
            .child(head_chip(Lucide::Laptop, "This computer".into(), palette))
            .child(div().flex_1())
            .child(
                div()
                    .id("resources-close")
                    .debug_selector(|| "resources-close".into())
                    .flex_none()
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(nexus_desktop_ui::tokens::radius::CONTROL))
                    .cursor_pointer()
                    .hover(|style| style.bg(palette.hover))
                    .on_click(cx.listener(|this, _, window, cx| this.host.close(window, cx)))
                    .child(glyph(Lucide::X, palette.icon)),
            )
    }

    /// The open tab's status, at the tab row's right end.
    pub fn load_status(&self, cx: &App) -> Option<LoadStatus> {
        match self.tab {
            Tab::Sessions => self.sessions_status(cx),
            Tab::Disk => self.disk_status(cx),
        }
    }

    /// A status link's click.
    pub fn run_status_action(&mut self, action: StatusAction, cx: &mut Context<Self>) {
        match action {
            StatusAction::RetrySessions => self.retry_sessions(cx),
            StatusAction::MeasureDiskAgain => self.measure_disk_again(cx),
        }
    }

    fn render_status(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let status = self.load_status(cx)?;
        let (body, action) = status_body(&status, palette);
        Some(
            body.when_some(action, |row, (label, action)| {
                row.child(
                    div()
                        .id("resources-status-action")
                        .debug_selector(|| "resources-status-action".into())
                        .text_color(palette.muted)
                        .cursor_pointer()
                        .hover(|style| style.text_color(palette.foreground))
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| this.run_status_action(action, cx))),
                )
            })
            .into_any_element(),
        )
    }

    fn render_tabs(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let sessions = count_element(&self.sessions_count(cx), palette);
        let disk = count_element(&self.disk_count(cx), palette);
        let status = self.render_status(palette, cx);
        let tab = |id: &'static str, icon: Lucide, label: &'static str, count: Option<AnyElement>, which: Tab| {
            let on = self.tab == which;
            h_flex()
                .id(id)
                .debug_selector(move || id.into())
                .h(px(34.))
                .px(px(10.))
                .gap(px(6.))
                .mb(px(-1.))
                .border_b_2()
                .border_color(if on { palette.strong } else { transparent_black() })
                .text_size(px(13.5))
                .text_color(if on { palette.strong } else { palette.muted })
                .when(on, |tab| tab.font_weight(FontWeight::MEDIUM))
                .when(!on, |tab| {
                    tab.cursor_pointer().hover(|style| style.text_color(palette.foreground))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.open_tab(which, cx)))
                .child(glyph(icon, if on { palette.foreground } else { palette.icon }).size(px(14.)))
                .child(label)
                .when_some(count, |tab, count| {
                    tab.child(div().font_weight(FontWeight::NORMAL).child(count))
                })
        };
        h_flex()
            .px(px(GUTTER))
            .pt(px(16.))
            .gap(px(4.))
            .border_b_1()
            .border_color(palette.border)
            .child(tab(
                "resources-tab-sessions",
                Lucide::Cpu,
                "Sessions",
                sessions,
                Tab::Sessions,
            ))
            .child(tab("resources-tab-disk", Lucide::HardDrive, "Disk", disk, Tab::Disk))
            .child(div().flex_1())
            .children(status.map(|status| div().pb(px(2.)).child(status)))
    }
}

/// A quiet chip in the head: "This computer".
fn head_chip(icon: Lucide, text: SharedString, palette: Palette) -> gpui_kit::Div {
    h_flex()
        .flex_none()
        .h(px(24.))
        .px(px(8.))
        .gap(px(6.))
        .rounded(px(nexus_desktop_ui::tokens::radius::CONTROL))
        .bg(palette.hover)
        .text_size(px(12.))
        .text_color(palette.muted)
        .child(glyph(icon, palette.icon).size(px(12.)))
        .child(text)
}

impl Focusable for ResourcesPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ResourcesPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        self.recompute_if_disk_moved(cx);
        let palette = nexus_desktop_ui::palette::current(cx);
        let body = match self.tab {
            Tab::Sessions => self.render_sessions(palette, window, cx),
            Tab::Disk => self.render_disk(palette, window, cx),
        };
        let bulk = (self.tab == Tab::Sessions)
            .then(|| self.render_bulk_bar(palette, cx))
            .flatten();
        let sheet = (self.tab == Tab::Sessions)
            .then(|| self.render_sheet(palette, cx))
            .flatten();
        let dialog = self.render_free_dialog(palette, cx);
        v_flex()
            .id("resources-page")
            .debug_selector(|| "resources-page".into())
            .key_context("ResourcesPage")
            .track_focus(&self.focus)
            // The free-disk dialog takes Enter and Esc first. Esc then closes the sheet, then clears the picked rows,
            // as the bulk bar's ✕, then empties the Disk tab's find field. ↑ ↓ move the sheet.
            .on_key_down(cx.listener(|this, event: &gpui_kit::KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "enter" if this.freeing.is_some() => this.run_free(cx),
                    "escape" if this.freeing.is_some() => this.cancel_free(cx),
                    "escape" if this.sheet.is_some() => this.close_sheet(cx),
                    "escape" if !this.sessions_ui.selection.is_empty() => this.clear_selection(cx),
                    "escape" if this.tab == Tab::Disk && !this.disk_ui.find_text.is_empty() => {
                        this.clear_disk_find(window, cx)
                    }
                    "up" if this.sheet.is_some() => this.step_sheet(-1, cx),
                    "down" if this.sheet.is_some() => this.step_sheet(1, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            // The sheet's edge, dragged: its left edge follows the pointer, held to the page's room.
            .on_drag_move(cx.listener(
                |this, event: &gpui_kit::DragMoveEvent<crate::sheet::SheetResize>, _, cx| {
                    let page = event.bounds;
                    this.resize_sheet(
                        crate::sheet_rules::sheet_width_at(
                            f32::from(event.event.position.x),
                            f32::from(page.right()),
                            f32::from(page.size.width),
                        ),
                        cx,
                    );
                },
            ))
            .relative()
            .size_full()
            .min_w(px(0.))
            .text_color(palette.foreground)
            .child(crate::sheet::measure_page(self.page_width.clone()))
            .child(self.render_head(palette, cx))
            .child(self.render_tabs(palette, cx))
            .child(
                div()
                    .id("resources-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .child(div().px(px(GUTTER)).pt(px(24.)).pb(px(40.)).child(body)),
            )
            .children(bulk)
            .children(sheet)
            .children(dialog)
    }
}
