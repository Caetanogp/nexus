use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::event::SessionAgent;

use super::SharedMemory;
use super::filter::Filter;
use crate::palette::Palette;
use crate::ui;
use nexus_desktop_ui::menu::{MenuTrigger, menu_box, menu_row};
use nexus_desktop_ui::tooltip;

impl SharedMemory {
    pub(super) fn exchange_controls(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let ready = !self.busy;
        let selected = match &self.filter {
            Filter::Repository(key) => Some(key),
            Filter::All | Filter::AllProjects => None,
        };
        let checkout = self.snapshot.checkouts.exchange_checkout(&self.snapshot.selection);
        let native = |agent: SessionAgent, importing: bool, cx: &mut Context<Self>| {
            let label = match agent {
                SessionAgent::Claude => "Claude Code",
                _ => "Codex",
            };
            let available = ready && (selected.is_none() || checkout.is_some());
            ui::button(
                SharedString::from(format!("memory-{importing}-{label}")),
                label,
                palette,
            )
            .debug_selector(move || format!("memory-{importing}-{label}"))
            .when(!available, |button| button.opacity(0.5))
            .on_click(cx.listener(move |this, _, _, cx| {
                if available {
                    this.exchange(agent, importing, cx);
                }
            }))
        };
        ui::group(
            [
                Some(
                    ui::setting_row(
                        "Import from",
                        "",
                        h_flex()
                            .gap_2()
                            .child(native(SessionAgent::Claude, true, cx))
                            .child(native(SessionAgent::Codex, true, cx)),
                        palette,
                    )
                    .into_any_element(),
                ),
                Some(
                    ui::setting_row(
                        "Export to",
                        "",
                        h_flex()
                            .gap_2()
                            .child(native(SessionAgent::Claude, false, cx))
                            .child(native(SessionAgent::Codex, false, cx))
                            .child(ui::button("memory-markdown", "Markdown", palette).on_click(cx.listener(
                                |this, _, _, cx| {
                                    if !this.busy {
                                        this.export_markdown(false, cx);
                                    }
                                },
                            ))),
                        palette,
                    )
                    .into_any_element(),
                ),
            ],
            palette,
        )
    }

    pub(super) fn exchange_scope_line(&self, palette: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let row = h_flex()
            .id("memory-exchange-scope")
            .debug_selector(|| "memory-exchange-scope".into())
            .relative()
            .gap_1()
            .items_center()
            .mb(px(8.));
        let Filter::Repository(key) = &self.filter else {
            return row.child(ui::setting_detail("Imports and exports your shared notes.", palette));
        };
        let checkout = self.snapshot.checkouts.exchange_checkout(&self.snapshot.selection);
        let detail = match checkout {
            Some(path) => format!("Imports into and exports {}", display_checkout(path)),
            None => "Choose a folder to import or export project notes.".into(),
        };
        let clones = self.snapshot.checkouts.for_repo(key);
        row.child(
            div()
                .min_w(px(0.))
                .text_size(px(12.5))
                .line_height(px(17.))
                .text_color(palette.text_3())
                .truncate()
                .child(tooltip::truncated("memory-checkout-path", detail)),
        )
        .when(clones.len() < 2, |row| {
            row.child(self.choose_folder_button(palette, cx))
        })
        .when(clones.len() > 1, |row| {
            let open = self.checkout_menu_open;
            row.child(ui::setting_detail("·", palette))
                .child(
                    ui::ghost_button("memory-change-checkout", "Change", palette)
                        .debug_selector(|| "memory-change-checkout".into())
                        .gap_1()
                        .child(ui::icon(IconName::ChevronDown, palette.icon).size(px(14.)))
                        .menu_trigger(open, cx, |this| this.checkout_menu_open, Self::toggle_checkout_menu)
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                this.toggle_checkout_menu(window, cx);
                                cx.stop_propagation();
                            }
                        })),
                )
                .when(open, |row| row.child(self.checkout_menu(clones, checkout, palette, cx)))
        })
    }

    fn toggle_checkout_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.checkout_menu_open = !self.checkout_menu_open;
        if self.checkout_menu_open {
            self.checkout_menu_focus.focus(window, cx);
        }
        cx.notify();
    }

    fn close_checkout_menu(&mut self, cx: &mut Context<Self>) {
        self.checkout_menu_open = false;
        cx.notify();
    }

    fn checkout_menu(
        &self,
        clones: &[PathBuf],
        checkout: Option<&Path>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let menu = menu_box("memory-checkout-menu", 320., palette)
            .debug_selector(|| "memory-checkout-menu".into())
            .track_focus(&self.checkout_menu_focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.close_checkout_menu(cx);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.close_checkout_menu(cx);
            }))
            .children(clones.iter().cloned().enumerate().map(|(index, path)| {
                let id = SharedString::from(format!("memory-checkout-{index}"));
                menu_row(
                    id.clone(),
                    display_checkout(&path).into(),
                    None,
                    checkout == Some(path.as_path()),
                    palette,
                )
                .debug_selector(move || id.to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.close_checkout_menu(cx);
                    this.pick_checkout(path.clone(), cx);
                }))
            }))
            .child(
                menu_row("memory-checkout-folder", "Choose folder…".into(), None, false, palette)
                    .debug_selector(|| "memory-checkout-folder".into())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_checkout_menu(cx);
                        if !this.busy {
                            this.browse(cx);
                        }
                    })),
            );
        deferred(div().absolute().top(px(ui::CONTROL_HEIGHT)).left_0().child(menu))
    }

    pub(super) fn choose_folder_button(&self, palette: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        ui::ghost_button("memory-repository", "Choose folder…", palette)
            .debug_selector(|| "memory-repository".into())
            .on_click(cx.listener(|this, _, _, cx| {
                if !this.busy {
                    this.browse(cx);
                }
            }))
    }
}

fn display_checkout(path: &Path) -> String {
    match dirs::home_dir().and_then(|home| path.strip_prefix(home).ok()) {
        Some(relative) if relative.as_os_str().is_empty() => "~".into(),
        Some(relative) => Path::new("~").join(relative).display().to_string(),
        None => path.display().to_string(),
    }
}
