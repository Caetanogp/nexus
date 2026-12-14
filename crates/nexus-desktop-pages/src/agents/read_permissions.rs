//! Preview and edit Antigravity's global Nexus tool grants.

use std::path::{Path, PathBuf};

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::local_agents::antigravity_permissions::{self, AllowlistStatus, GrantGroup};
use nexus_workbench::mcp_servers::{ANTIGRAVITY_GRANT_SERVERS, antigravity_allow_rules};

use super::super::desktop_app::{off_thread, tilde};
use super::super::{palette, ui};
use crate::palette::Palette;

fn non_empty_env(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn config_path() -> Result<PathBuf, String> {
    let home = if cfg!(windows) {
        non_empty_env("USERPROFILE").or_else(|| non_empty_env("HOME"))
    } else {
        non_empty_env("HOME").or_else(|| non_empty_env("USERPROFILE"))
    }
    .ok_or_else(|| "Could not find your home directory.".to_string())?;
    Ok(nexus_client::local_agents::antigravity_config(Path::new(&home)))
}

pub(super) struct ReadPermissions {
    rules: Vec<String>,
    status: Option<AllowlistStatus>,
    preview_open: bool,
    confirm_remove: Option<GrantGroup>,
    loading: bool,
    saving: bool,
    /// Monotonic request counter: drops out-of-order async results from earlier refreshes or writes.
    revision: u64,
    read_error: Option<SharedString>,
    write_error: Option<SharedString>,
}

const HELP: &str = "Allow Antigravity to use read-only Nexus tools without asking.";

impl ReadPermissions {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            rules: antigravity_allow_rules(),
            status: None,
            preview_open: false,
            confirm_remove: None,
            loading: false,
            saving: false,
            revision: 0,
            read_error: None,
            write_error: None,
        };
        this.start_refresh(false, cx);
        this
    }

    /// Re-reads `~/.gemini/config/config.json` off the UI thread.
    /// Keeps any visible write error intact when triggered by background focus events.
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.start_refresh(false, cx);
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        self.write_error = None;
        self.start_refresh(true, cx);
    }

    fn start_refresh(&mut self, explicit: bool, cx: &mut Context<Self>) {
        if self.saving || (explicit && self.loading) {
            return;
        }
        self.revision += 1;
        let rev = self.revision;
        self.loading = true;
        if explicit {
            self.read_error = None;
            cx.notify();
        }
        let rules = self.rules.clone();
        off_thread(
            cx,
            move || {
                config_path()
                    .and_then(|path| antigravity_permissions::inspect(&path, &rules, &ANTIGRAVITY_GRANT_SERVERS))
            },
            move |this: &mut ReadPermissions, result, _| {
                if rev != this.revision {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(status) => {
                        if this.status.as_ref() != Some(&status) {
                            this.confirm_remove = None;
                        }
                        this.status = Some(status);
                        this.read_error = None;
                    }
                    Err(error) => {
                        this.status = None;
                        this.confirm_remove = None;
                        this.read_error = Some(error.into());
                    }
                }
            },
        );
    }

    fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        self.preview_open = !self.preview_open;
        self.confirm_remove = None;
        self.write_error = None;
        cx.notify();
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.revision += 1;
        let rev = self.revision;
        self.loading = false;
        self.saving = true;
        self.confirm_remove = None;
        self.read_error = None;
        self.write_error = None;
        let rules = self.rules.clone();
        off_thread(
            cx,
            move || {
                config_path().and_then(|path| antigravity_permissions::add(&path, &rules, &ANTIGRAVITY_GRANT_SERVERS))
            },
            move |this: &mut ReadPermissions, result, _| {
                if rev != this.revision {
                    return;
                }
                this.saving = false;
                match result {
                    Ok(status) => {
                        this.status = Some(status);
                        this.preview_open = false;
                    }
                    Err(error) => this.write_error = Some(error.into()),
                }
            },
        );
        cx.notify();
    }

    fn request_remove(&mut self, group: GrantGroup, cx: &mut Context<Self>) {
        let Some(status) = &self.status else { return };
        if self.saving || group.rules(status).is_empty() {
            return;
        }
        if self.confirm_remove != Some(group) {
            self.confirm_remove = Some(group);
            cx.notify();
            return;
        }
        let reviewed = group.rules(status).to_vec();
        self.revision += 1;
        let rev = self.revision;
        self.loading = false;
        self.saving = true;
        self.confirm_remove = None;
        self.read_error = None;
        self.write_error = None;
        let rules = self.rules.clone();
        off_thread(
            cx,
            move || {
                config_path().and_then(|path| {
                    antigravity_permissions::remove(&path, &rules, &ANTIGRAVITY_GRANT_SERVERS, group, &reviewed)
                })
            },
            move |this: &mut ReadPermissions, result, _| {
                if rev != this.revision {
                    return;
                }
                this.saving = false;
                match result {
                    Ok(status) => {
                        this.status = Some(status);
                        this.preview_open = false;
                    }
                    Err(error) => this.write_error = Some(error.into()),
                }
            },
        );
        cx.notify();
    }

    fn active_error(&self) -> Option<SharedString> {
        self.write_error.clone().or_else(|| self.read_error.clone())
    }

    fn detail(&self) -> String {
        let Some(status) = &self.status else {
            return if self.loading {
                "Checking ~/.gemini/config/config.json…".to_string()
            } else {
                HELP.to_string()
            };
        };
        permission_detail(status, self.rules.len())
    }

    fn control(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        if self.saving {
            return ui::disabled_button("agents-antigravity-reads-saving", "Saving…", palette).into_any_element();
        }
        let Some(status) = &self.status else {
            if self.loading {
                return ui::disabled_button("agents-antigravity-reads-loading", "Checking…", palette)
                    .into_any_element();
            }
            return ui::button("agents-antigravity-reads-retry", "Retry", palette)
                .on_click(cx.listener(|this, _, _, cx| this.retry(cx)))
                .into_any_element();
        };
        let toggle_label = if self.preview_open {
            "Hide"
        } else if status.missing.is_empty() {
            "View"
        } else {
            "Review rules"
        };
        if status.all_allowed() {
            return h_flex()
                .gap(px(8.))
                .items_center()
                .child(ui::status("Allowed", Palette::success(), palette))
                .child(
                    ui::ghost_button("agents-antigravity-reads-toggle", toggle_label, palette)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_preview(cx))),
                )
                .into_any_element();
        }
        if !status.overridden_by.is_empty() && status.missing.is_empty() {
            return h_flex()
                .gap(px(8.))
                .items_center()
                .child(ui::status("Overridden", palette.warning, palette))
                .child(
                    ui::ghost_button("agents-antigravity-reads-toggle", toggle_label, palette)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_preview(cx))),
                )
                .into_any_element();
        }
        if self.preview_open {
            ui::ghost_button("agents-antigravity-reads-toggle", toggle_label, palette)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_preview(cx)))
                .into_any_element()
        } else {
            ui::button("agents-antigravity-reads-toggle", toggle_label, palette)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_preview(cx)))
                .into_any_element()
        }
    }

    fn preview(&self, status: &AllowlistStatus, palette: Palette, cx: &mut Context<Self>) -> Div {
        let path = tilde(&status.path.to_string_lossy());
        let adding = !status.missing.is_empty();
        let removing_read_only = self.confirm_remove == Some(GrantGroup::ReadOnly);
        let (heading, shown_rules) = if removing_read_only {
            (
                format!("Remove these saved rules from {path}."),
                status.present.as_slice(),
            )
        } else if adding {
            (format!("Add these rules to {path}."), status.missing.as_slice())
        } else {
            (format!("Read-only Nexus tool rules in {path}."), self.rules.as_slice())
        };
        let wildcard_note = wildcard_note(status);

        let override_note = (!status.overridden_by.is_empty()).then(|| {
            div()
                .w_full()
                .min_w(px(0.))
                .text_size(px(11.5))
                .text_color(palette.warning)
                .child(format!(
                    "Ask/deny rules take precedence over allow: {}. Edit or remove them in Antigravity (/permissions).",
                    status.overridden_by.join(", ")
                ))
        });

        let list = (!shown_rules.is_empty()).then(|| tool_list("agents-antigravity-reads-list", shown_rules, palette));

        let cancel = (removing_read_only || (adding && self.confirm_remove.is_none())).then(|| {
            ui::ghost_button("agents-antigravity-reads-cancel", "Cancel", palette)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_preview(cx)))
        });
        let add = (adding && self.confirm_remove.is_none()).then(|| {
            let count = status.missing.len();
            let label = if count == 1 {
                "Add 1 rule".to_string()
            } else {
                format!("Add {count} rules")
            };
            ui::primary_button("agents-antigravity-reads-apply", label, palette)
                .on_click(cx.listener(|this, _, _, cx| this.apply(cx)))
        });
        let remove = (!status.present.is_empty() && self.confirm_remove != Some(GrantGroup::Other)).then(|| {
            let label = if removing_read_only {
                "Confirm remove"
            } else {
                "Remove rules"
            };
            ui::danger_button("agents-antigravity-reads-remove", label, palette)
                .on_click(cx.listener(|this, _, _, cx| this.request_remove(GrantGroup::ReadOnly, cx)))
        });

        div().w_full().min_w(px(0.)).px(px(16.)).pb(px(12.)).child(
            v_flex()
                .w_full()
                .min_w(px(0.))
                .p(px(12.))
                .gap(px(8.))
                .rounded(px(8.))
                .bg(ui::inset(palette))
                .border_1()
                .border_color(palette.border)
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.))
                        .text_size(px(12.))
                        .text_color(palette.foreground)
                        .child(heading),
                )
                .children(override_note)
                .children(wildcard_note.map(|note| div().text_size(px(11.5)).text_color(palette.faint).child(note)))
                .children(list)
                .child(
                    h_flex()
                        .flex_wrap()
                        .justify_between()
                        .items_center()
                        .gap(px(8.))
                        .pt(px(8.))
                        .border_t_1()
                        .border_color(palette.border)
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(160.))
                                .text_size(px(11.5))
                                .text_color(palette.faint)
                                .child("Applies to new Antigravity sessions."),
                        )
                        .children(cancel)
                        .children(remove)
                        .children(add),
                )
                .when(!removing_read_only && !status.other.is_empty(), |preview| {
                    preview.child(self.other_grants(status, palette, cx))
                }),
        )
    }

    fn other_grants(&self, status: &AllowlistStatus, palette: Palette, cx: &mut Context<Self>) -> Div {
        let confirming = self.confirm_remove == Some(GrantGroup::Other);
        let label = if confirming {
            "Confirm remove"
        } else {
            "Remove other grants"
        };
        v_flex()
            .gap(px(4.))
            .pt(px(8.))
            .border_t_1()
            .border_color(palette.border)
            .child(div().text_size(px(12.)).child("Other grants for Nexus tools"))
            .child(
                div().text_size(px(11.5)).text_color(palette.faint).child(
                    "These skip Antigravity's check in Auto and Default unless an ask or deny rule overrides them.",
                ),
            )
            .child(tool_list("agents-antigravity-other-grants", &status.other, palette))
            .child(
                h_flex()
                    .gap(px(8.))
                    .justify_end()
                    .when(confirming, |row| {
                        row.child(
                            ui::ghost_button("agents-antigravity-other-cancel", "Cancel", palette)
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_preview(cx))),
                        )
                    })
                    .child(
                        ui::danger_button("agents-antigravity-other-remove", label, palette)
                            .on_click(cx.listener(|this, _, _, cx| this.request_remove(GrantGroup::Other, cx))),
                    ),
            )
    }
}

fn permission_detail(status: &AllowlistStatus, total: usize) -> String {
    let mut detail = if !status.overridden_by.is_empty() {
        format!(
            "Ask or deny rules override some grants. {}",
            status.overridden_by.join(", ")
        )
    } else if status.all_allowed() {
        format!(
            "Antigravity runs all {total} read-only Nexus tools without asking. Applies to new Antigravity sessions."
        )
    } else if status.missing.len() < total {
        format!(
            "{} of {total} read-only Nexus tools have no grant.",
            status.missing.len()
        )
    } else {
        HELP.to_string()
    };
    if !status.other.is_empty() {
        let count = status.other.len();
        let noun = if count == 1 { "grant" } else { "grants" };
        detail.push_str(&format!(" {count} other {noun}."));
    }
    detail
}

fn wildcard_note(status: &AllowlistStatus) -> Option<String> {
    (!status.covered_by.is_empty()).then(|| format!("Wildcard grants in use: {}", status.covered_by.join(", ")))
}

pub(super) fn tool_list(id: &'static str, rules: &[String], palette: Palette) -> Stateful<Div> {
    v_flex()
        .id(id)
        .w_full()
        .min_w(px(0.))
        .max_h(px(180.))
        .overflow_y_scroll()
        .gap(px(2.))
        .font_family(ui::MONO)
        .text_size(px(11.5))
        .line_height(px(17.))
        .text_color(palette.muted)
        .children(rules.iter().map(|rule| div().min_w(px(0.)).child(rule.clone())))
}

impl Render for ReadPermissions {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(cx);
        let control = self.control(palette, cx);
        let preview = if self.preview_open {
            self.status.as_ref().map(|status| self.preview(status, palette, cx))
        } else {
            None
        };
        v_flex()
            .w_full()
            .min_w(px(0.))
            .child(ui::setting_row(
                "Read-only Nexus tools",
                self.detail(),
                control,
                palette,
            ))
            .children(preview)
            .children(
                self.active_error()
                    .map(|error| ui::error_line(error, palette).px(px(16.)).pb(px(10.))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn read_permissions_show_partial_wildcard_coverage_and_other_grants() {
        let status = AllowlistStatus {
            path: PathBuf::new(),
            missing: vec!["mcp(nexus_app/list_sessions)".into()],
            present: Vec::new(),
            other: vec!["mcp(nexus_app/oldTool)".into()],
            covered_by: vec!["mcp(nexus/*)".into()],
            overridden_by: Vec::new(),
        };

        assert_eq!(
            permission_detail(&status, 2),
            "1 of 2 read-only Nexus tools have no grant. 1 other grant."
        );
        assert_eq!(
            wildcard_note(&status).as_deref(),
            Some("Wildcard grants in use: mcp(nexus/*)")
        );
    }
}
