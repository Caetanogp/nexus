//! The This computer tab (design `pag_8x0WthVvlrT8`, board S5): the person's own settings for the project here, admin
//! or not. Its folder (the project's own copy) with which repositories are cloned in it, where its new sessions run,
//! the setup each new session's worktree runs here (`computer_setup.rs`, boards TC2 and TC3), whether agents trust the
//! folder and share memory from it, and how the sidebar shows it. The window reads and changes them
//! (`project_settings_here.rs`); the page only draws them.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::super::glyph;
use super::super::project_memory_menu::{CHOICES, radio};
use super::super::project_settings_here::Here;
use super::general::{card_row, icon_button, section, section_head};
use super::view::{list, small_button};
use super::{ProjectPage, Target};
use crate::palette::Palette;

impl ProjectPage {
    pub(super) fn render_computer(&mut self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(here) = self.here(cx) else {
            return div().into_any_element();
        };
        let gateway = self.gateway_id().is_some();
        let now = std::time::Instant::now();
        self.arrival.see(here.folder.is_some(), now);
        // The set-up ended with no folder (Cancel, here or in the dialog): the choices come back (board M2).
        self.choices_back.see(here.setting_up.is_none(), now);
        // A folder linked just now: the parts that need it rise into place (board M1).
        let (rising, seq) = (self.arrival.rising(now), self.arrival.seq);
        let arrive = |element: Div, part: &'static str| -> AnyElement {
            if rising {
                crate::motion::arrive(element, ElementId::NamedInteger(part.into(), seq), 4.).into_any_element()
            } else {
                element.into_any_element()
            }
        };
        let mut column = v_flex().max_w(px(super::view::COLUMN));
        column = column.child(arrive(self.render_folder(&here, palette, cx), "here-arrive-folder"));
        if here.locals.is_empty() && gateway {
            // Nothing here yet: only the way to set it up, then how the sidebar shows it.
            return column
                .child(self.render_sidebar_part(&here, palette, cx))
                .into_any_element();
        }
        if let Some(runs) = here.runs {
            column = column.child(arrive(self.render_runs(runs, palette, cx), "here-arrive-runs"));
        }
        if let (true, Some(local)) = (gateway, here.locals.first()) {
            column = column.child(arrive(self.render_here_setup(local, palette, cx), "here-arrive-setup"));
        }
        column
            .child(arrive(self.render_agents(&here, palette, cx), "here-arrive-agents"))
            .child(self.render_sidebar_part(&here, palette, cx))
            .into_any_element()
    }

    fn render_folder(&self, here: &Here, palette: Palette, cx: &mut Context<Self>) -> Div {
        let gateway = self.gateway_id().map(str::to_string);
        let Some(folder) = here.folder.clone() else {
            let Some(id) = gateway else {
                return div();
            };
            if let Some(setting_up) = &here.setting_up {
                return self.render_setting_up(setting_up, palette, cx);
            }
            return self.render_folder_choices(here, id, palette, cx);
        };
        let shown = crate::paths::shown(&folder);
        let reveal = icon_button("project-here-reveal", Lucide::ExternalLink, true, palette)
            .tooltip(|window, cx| Tooltip::new("Show in files").build(window, cx))
            .on_click(cx.listener(|this, _, window, cx| {
                this.here_do(window, cx, |workspace, row, gateway, _, cx| {
                    Here::reveal(workspace, row, gateway, cx)
                });
            }));
        let change = gateway.clone().map(|id| {
            small_button("project-here-change", None, "Change…", false, true, palette).on_click(cx.listener(
                move |this, _, window, cx| {
                    let id = id.clone();
                    this.here_do(window, cx, move |_, _, _, _, cx| Here::change_folder(&id, cx));
                },
            ))
        });
        let field = h_flex()
            .debug_selector(|| "project-here-folder".into())
            .h(px(36.))
            .pl(px(10.))
            .pr(px(4.))
            .gap(px(8.))
            .rounded(px(crate::tokens::radius::CONTROL))
            .border_1()
            .border_color(palette.border)
            .child(glyph(Lucide::Folder, palette.icon).size(px(14.)))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .font_family(crate::pages::ui::MONO)
                    .text_size(px(12.5))
                    .child(shown),
            )
            .child(reveal)
            .children(change);
        let mut body = v_flex().child(field);
        if !here.repos.is_empty() {
            let rows =
                here.repos
                    .iter()
                    .enumerate()
                    .map(|(ix, repo)| {
                        let id = SharedString::from(format!("project-here-repo-{ix}"));
                        if repo.cloned {
                            let dir = if repo.dir == "." {
                                "this folder".to_string()
                            } else {
                                format!("{}/", repo.dir)
                            };
                            return card_row(id, Lucide::Check, repo.full_name.clone(), None, palette)
                                .child(
                                    div()
                                        .flex_none()
                                        .font_family(crate::pages::ui::MONO)
                                        .text_size(px(12.))
                                        .text_color(palette.faint)
                                        .child(dir),
                                )
                                .into_any_element();
                        }
                        let project = self.gateway_id().map(str::to_string).unwrap_or_default();
                        card_row(
                            id,
                            Lucide::Download,
                            repo.full_name.clone(),
                            Some("Not cloned here yet".into()),
                            palette,
                        )
                        .child(
                            small_button(format!("project-here-clone-{ix}"), None, "Clone", false, true, palette)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let project = project.clone();
                                    this.here_do(window, cx, move |workspace, row, _, window, cx| {
                                        Here::clone_from_page(workspace, row, &project, window, cx)
                                    });
                                })),
                        )
                        .into_any_element()
                    })
                    .collect();
            body = body.child(div().mt(px(8.)).child(list(rows, palette)));
        }
        section(
            section_head(
                "Folder",
                Some(
                    if gateway.is_some() {
                        "This project's own copy here"
                    } else {
                        "The project's folder"
                    }
                    .into(),
                ),
                None,
                palette,
            ),
            None,
            body,
            palette,
        )
    }

    fn render_runs(
        &self,
        runs: super::super::project_settings_here::RunsHere,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = self.gateway_id().unwrap_or_default().to_string();
        let option = |key: &'static str, icon: Lucide, label: &'static str, on: bool, enabled: bool| {
            h_flex()
                .id(key)
                .debug_selector(move || if on { format!("{key}-on") } else { key.to_string() })
                .h(px(30.))
                .px(px(12.))
                .gap(px(6.))
                .rounded_full()
                .text_size(px(12.5))
                .when(on, |option| {
                    option
                        .bg(palette.raised)
                        .border_1()
                        .border_color(palette.border)
                        .text_color(palette.strong)
                        .font_weight(FontWeight::MEDIUM)
                })
                .when(!on, |option| option.text_color(palette.muted))
                .when(!enabled, |option| option.opacity(0.4))
                .when(enabled && !on, |option| {
                    option
                        .cursor_pointer()
                        .hover(|style| style.text_color(palette.foreground))
                })
                .child(glyph(icon, if on { palette.foreground } else { palette.icon }).size(px(14.)))
                .child(label)
        };
        let (here_id, cloud_id) = (id.clone(), id);
        let on_here = option(
            "project-here-runs-here",
            Lucide::Laptop,
            "On this computer",
            !runs.cloud,
            true,
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            let id = here_id.clone();
            this.here_do(window, cx, move |workspace, _, _, _, cx| {
                Here::set_runs(workspace, &id, false, cx)
            });
        }));
        let segmented = h_flex()
            .debug_selector(|| "project-here-runs".into())
            .p(px(2.))
            .gap(px(2.))
            .rounded_full()
            .bg(palette.hover)
            .child({
                let enabled = runs.blocked.is_none();
                option(
                    "project-here-runs-cloud",
                    Lucide::Cloud,
                    "In the cloud",
                    runs.cloud,
                    enabled,
                )
                .when(enabled, |option| {
                    option.on_click(cx.listener(move |this, _, window, cx| {
                        let id = cloud_id.clone();
                        this.here_do(window, cx, move |workspace, _, _, _, cx| {
                            Here::set_runs(workspace, &id, true, cx)
                        });
                    }))
                })
            })
            .child(on_here);
        section(
            section_head("New sessions run", None, None, palette),
            None,
            v_flex()
                .items_start()
                .child(segmented)
                .children(runs.blocked.map(|why| {
                    div()
                        .mt(px(8.))
                        .text_size(px(12.5))
                        .text_color(palette.muted)
                        .child(why)
                })),
            palette,
        )
    }

    fn render_agents(&self, here: &Here, palette: Palette, cx: &mut Context<Self>) -> Div {
        let trust_locked = here.trusted.is_none() || here.trust_saving;
        let trusted = here.trusted.unwrap_or(false);
        let switch = crate::pages::ui::switch("project-here-trust", trusted, trust_locked, palette)
            .debug_selector(|| "project-here-trust".into());
        let switch = if trust_locked {
            switch
        } else {
            switch.on_click(cx.listener(move |this, _, window, cx| {
                this.here_do(window, cx, move |workspace, row, gateway, _, cx| {
                    Here::set_trust(workspace, row, gateway, !trusted, cx)
                });
            }))
        };
        let trust = card_row(
            "project-here-trust-row",
            Lucide::Shield,
            "Trust this folder",
            Some(
                if here.trusted.is_none() && !here.trust_reading {
                    "Could not check this folder's trust. Try again."
                } else {
                    "Agents use the project's own settings here without asking."
                }
                .into(),
            ),
            palette,
        )
        .child(switch)
        .when(here.trusted.is_none(), |row| {
            row.child(
                small_button(
                    "project-here-trust-retry",
                    None,
                    if here.trust_reading {
                        "Checking trust…"
                    } else {
                        "Retry trust check"
                    },
                    false,
                    !here.trust_reading,
                    palette,
                )
                .when(!here.trust_reading, |button| {
                    button.on_click(cx.listener(|this, _, window, cx| {
                        this.here_do(window, cx, |workspace, row, gateway, _, cx| {
                            Here::read(workspace, row, gateway, cx)
                        });
                    }))
                }),
            )
        });
        let memory_locked = here.memory.is_none() || here.memory_saving;
        let choices = CHOICES.map(|(sharing, key, label, detail)| {
            let on = here.memory == Some(sharing);
            h_flex()
                .id(key)
                .debug_selector(move || if on { format!("{key}-selected") } else { key.to_string() })
                .items_start()
                .gap(px(8.))
                .py(px(3.))
                .text_size(px(12.5))
                .text_color(if on { palette.foreground } else { palette.muted })
                .when(memory_locked, |choice| choice.opacity(0.6))
                .when(!memory_locked && !on, |choice| {
                    choice
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.here_do(window, cx, move |workspace, row, gateway, _, cx| {
                                Here::set_memory(workspace, row, gateway, sharing, cx)
                            });
                        }))
                })
                .child(div().pt(px(2.)).child(radio(on, palette)))
                .child(div().flex_1().min_w(px(0.)).child(format!("{label} · {detail}")))
        });
        let memory = h_flex()
            .id("project-here-memory")
            .debug_selector(|| "project-here-memory".into())
            .items_start()
            .px(px(12.))
            .py(px(10.))
            .gap(px(10.))
            .child(div().pt(px(1.)).child(glyph(Lucide::Brain, palette.icon).size(px(16.))))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(div().mb(px(4.)).text_size(px(13.)).child("Memory"))
                    .children(choices),
            );
        section(
            section_head("Agents in this folder", None, None, palette),
            None,
            list(vec![trust.into_any_element(), memory.into_any_element()], palette),
            palette,
        )
    }

    fn render_sidebar_part(&self, here: &Here, palette: Palette, cx: &mut Context<Self>) -> Div {
        let pinned = here.pinned;
        let pin = card_row("project-here-pin-row", Lucide::Pin, "Pin to the top", None, palette).child(
            crate::pages::ui::switch("project-here-pin", pinned, false, palette).on_click(cx.listener(
                move |this, _, window, cx| {
                    this.here_do(window, cx, move |workspace, row, gateway, _, cx| {
                        Here::set_pinned(workspace, row, gateway, !pinned, cx)
                    });
                },
            )),
        );
        let mut rows = vec![pin.into_any_element()];
        if let (Some(hidden), Target::Gateway { id }) = (here.hidden, &self.target) {
            let id = id.clone();
            rows.push(
                card_row(
                    "project-here-hide-row",
                    Lucide::EyeOff,
                    "Hide on this computer",
                    Some("It waits under Archived. Nothing changes for anyone else.".into()),
                    palette,
                )
                .child(
                    crate::pages::ui::switch("project-here-hide", hidden, false, palette).on_click(cx.listener(
                        move |this, _, window, cx| {
                            let id = id.clone();
                            this.here_do(window, cx, move |workspace, _, _, _, cx| {
                                workspace.hide_gateway_project(&id, !hidden, cx)
                            });
                        },
                    )),
                )
                .into_any_element(),
            );
        }
        section(
            section_head("Sidebar", None, None, palette),
            None,
            list(rows, palette),
            palette,
        )
    }
}
