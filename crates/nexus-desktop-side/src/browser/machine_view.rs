//! A cloud session's Browser tab shows the agent's own browser on the machine, read-only: its tabs, and the latest
//! frame of the one picked, with [`LABEL`]. The machine's host pushes the tabs after each agent action
//! (`machines::machine_tabs`). A push redraws the pane, and a frame is asked for only once the pane has drawn since
//! (`Machines::browser_frame`). A hidden pane does not draw, so nothing crosses the relay while nobody watches. The
//! person's own pages, on the machine's forwarded ports, stay in the pane's tabs: the agent's browser shows while no
//! page of theirs does.

use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_browser::place::Place;
use nexus_workbench::browser_routing::machine::{Frame, LABEL, Tab, Tabs};

use super::Browser;
use crate::palette::Palette;
use crate::tokens::radius;

/// How often the pane looks at the pushed tabs.
const LOOK: Duration = Duration::from_millis(500);
/// How long a frame that failed waits before it is asked for again.
const RETRY: Duration = Duration::from_secs(5);

/// What the pane holds of the machine's browser.
#[derive(Default)]
pub(super) struct MachineView {
    tabs: Option<Tabs>,
    /// When the tabs last changed, or a failed frame's wait ended: a draw after it says that the pane shows.
    changed: Option<Instant>,
    /// The tab the person picked to look at; else the agent's active tab.
    picked: Option<String>,
    /// The frame on screen: its tab, the push it belongs to, and its pixels.
    frame: Option<(String, u64, Arc<RenderImage>)>,
    /// A frame is on its way.
    asking: bool,
    /// When a frame last failed.
    failed: Option<Instant>,
}

impl MachineView {
    /// Keeps the pushed tabs. Whether the pane must draw again: they changed, or a failed frame's wait ended.
    fn take(&mut self, tabs: Option<Tabs>, now: Instant) -> bool {
        let seq = |tabs: &Option<Tabs>| tabs.as_ref().map(|tabs| tabs.seq);
        let retry = self.failed.is_some_and(|at| now.duration_since(at) >= RETRY);
        let changed = seq(&self.tabs) != seq(&tabs);
        self.tabs = tabs;
        if changed || retry {
            self.failed = None;
            self.changed = Some(now);
        }
        changed || retry
    }

    /// The tab to ask a frame of now: the pane last drew at `drawn`.
    fn ask(&mut self, drawn: Instant) -> Option<String> {
        let tabs = self.tabs.as_ref()?;
        let tab = shown_tab(tabs, self.picked.as_deref())?;
        let frame = self.frame.as_ref().map(|(of, seq, _)| (of.as_str(), *seq));
        let shows = self.changed.is_some_and(|changed| drawn > changed);
        if self.asking || self.failed.is_some() || !shows || !wants_frame(tabs, &tab, frame) {
            return None;
        }
        self.asking = true;
        Some(tab)
    }
}

/// The tab to show: the one picked while it is still open, else the agent's active tab, else the first.
fn shown_tab(tabs: &Tabs, picked: Option<&str>) -> Option<String> {
    let open = |id: &str| tabs.tabs.iter().any(|tab| tab.tab == id);
    picked
        .filter(|id| open(id))
        .or(tabs.active.as_deref().filter(|id| open(id)))
        .or(tabs.tabs.first().map(|tab| tab.tab.as_str()))
        .map(str::to_string)
}

/// Whether tab `tab` needs a new frame: none shows, it shows another tab, or the tabs changed since.
fn wants_frame(tabs: &Tabs, tab: &str, frame: Option<(&str, u64)>) -> bool {
    match frame {
        Some((of, seq)) => of != tab || seq < tabs.seq,
        None => true,
    }
}

/// A tab's name in the list: its title, else its address without the scheme.
fn tab_label(tab: &Tab) -> String {
    let title = tab.title.trim();
    if !title.is_empty() {
        return title.to_string();
    }
    let url = tab.url.split_once("://").map_or(tab.url.as_str(), |(_, rest)| rest);
    url.trim_end_matches('/').to_string()
}

/// A frame's pixels, as GPUI draws them (BGRA).
fn frame_image(frame: &Frame) -> Result<Arc<RenderImage>, String> {
    if frame.media_type != "image/jpeg" {
        return Err("Not a JPEG frame.".into());
    }
    let bytes = STANDARD
        .decode(&frame.data)
        .map_err(|_| "The frame could not be decoded.".to_string())?;
    let mut picture = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg)
        .map_err(|error| format!("The frame could not be decoded: {error}."))?
        .into_rgba8();
    for pixel in picture.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(picture)])))
}

impl Browser {
    /// For a cloud session: follows the agent's tabs on the machine, and asks for a frame when they changed and the
    /// pane shows. None for any other session.
    pub(super) fn follow_machine(&self, cx: &mut Context<Self>) -> Option<Task<()>> {
        let Some(Place::Cloud(machine)) = &self.place else {
            return None;
        };
        let (machine, thread) = (machine.clone(), self.session.clone());
        // The last frame's texture leaves the atlas with the pane.
        cx.on_release(|browser, cx| {
            if let Some((.., image)) = browser.machine.frame.take() {
                cx.drop_image(image, None);
            }
        })
        .detach();
        Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(nexus_desktop_services::wakeups::pace(LOOK, cx))
                    .await;
                let tabs = crate::machines::machine_tabs(&machine, &thread);
                let Ok(ask) = this.update(cx, |browser, cx| browser.machine_tabs(tabs, cx)) else {
                    break;
                };
                let Some(tab) = ask else { continue };
                let answer = crate::machines::get()
                    .browser_frame(&machine, &thread, Some(tab))
                    .await
                    .unwrap_or_else(|_| Err("The app is closing.".into()));
                let frame = cx
                    .background_executor()
                    .spawn(async move { answer.and_then(|frame| frame_image(&frame).map(|image| (frame, image))) })
                    .await;
                if this.update(cx, |browser, cx| browser.machine_frame(frame, cx)).is_err() {
                    break;
                }
            }
        }))
    }

    /// The pushed tabs, kept. The tab to ask a frame of, when the pane shows and needs one.
    fn machine_tabs(&mut self, tabs: Option<Tabs>, cx: &mut Context<Self>) -> Option<String> {
        if self.is_retired() {
            return None;
        }
        if self.machine.take(tabs, Instant::now()) {
            cx.notify();
        }
        self.machine.ask(self.drawn)
    }

    /// A frame came back, or its error. A failed one keeps the last frame on screen and is asked for again later.
    fn machine_frame(&mut self, frame: Result<(Frame, Arc<RenderImage>), String>, cx: &mut Context<Self>) {
        self.machine.asking = false;
        match frame {
            Ok((frame, image)) => {
                // The old frame's texture leaves the atlas, or every frame would stay in GPU memory.
                if let Some((.., old)) = self.machine.frame.replace((frame.tab, frame.seq, image)) {
                    cx.drop_image(old, None);
                }
                cx.notify();
            }
            Err(error) => {
                log::debug!("the cloud machine's browser gave no frame: {error}");
                self.machine.failed = Some(Instant::now());
            }
        }
    }

    /// The machine's browser in the pane, when the agent has opened tabs there.
    pub(super) fn render_machine(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tabs = self.machine.tabs.as_ref().filter(|tabs| !tabs.tabs.is_empty())?;
        let shown = shown_tab(tabs, self.machine.picked.as_deref());
        let image = self
            .machine
            .frame
            .as_ref()
            .filter(|(of, ..)| Some(of) == shown.as_ref())
            .map(|(.., image)| image.clone());
        let url = tabs
            .tabs
            .iter()
            .find(|tab| Some(&tab.tab) == shown.as_ref())
            .map(|tab| tab.url.clone())
            .unwrap_or_default();
        let chips = tabs.tabs.iter().enumerate().map(|(index, tab)| {
            let on = Some(&tab.tab) == shown.as_ref();
            let id = tab.tab.clone();
            div()
                .id(("machine-tab", index))
                .h(px(24.))
                .px(px(8.))
                .flex()
                .items_center()
                .max_w(px(180.))
                .overflow_hidden()
                .rounded(px(radius::CONTROL))
                .text_size(px(12.))
                .when(on, |chip| chip.bg(palette.selected).text_color(palette.foreground))
                .when(!on, |chip| {
                    chip.text_color(palette.muted).hover(|style| style.bg(palette.hover))
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.machine.picked = Some(id.clone());
                    cx.notify();
                }))
                .child(div().truncate().child(tab_label(tab)))
        });
        Some(
            v_flex()
                .flex_1()
                .min_h(px(0.))
                .gap(px(6.))
                .p(px(8.))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(palette.muted)
                        .child(LABEL),
                )
                .child(h_flex().flex_none().gap(px(4.)).flex_wrap().children(chips))
                .child(
                    div()
                        .flex_1()
                        .min_h(px(0.))
                        .rounded(px(radius::CONTROL))
                        .border_1()
                        .border_color(palette.border)
                        .overflow_hidden()
                        .children(image.map(|image| {
                            img(ImageSource::Render(image))
                                .size_full()
                                .object_fit(ObjectFit::Contain)
                        })),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(palette.muted)
                        .truncate()
                        .child(url),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
#[path = "machine_view_tests.rs"]
mod tests;
