//! Adding a server in Settings › Servers: "+ Add server" puts a draft row at the top of the list. The draft is a row
//! from the first keystroke, with the same pill as the others; once saved it becomes the server's row in place, and
//! the connection's state takes over ("Installing…", then "Not signed in" with Sign in).
//!
//! The draft's steps ([`Draft`]): Not checked → Checking… → Reachable (or Can't connect, or Not supported) → Adding…
//! Editing the host after a check goes back to Not checked, so a result never stays on screen for a host it did not
//! check. Cancel drops the draft at any step before Adding.

use std::time::Instant;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_core::servers::ServerCheck;

use super::super::ui;
use super::details::{command, item, raw_text, sub};
use super::server_row::{pending_button, pill};
use super::state::Tone;
use super::{ServersPage, agent_name};
use crate::machine_view::{plain_reason, suggested_name};
use crate::palette::Palette;

/// Where the draft row is.
#[derive(Debug, Clone)]
pub(super) enum Draft {
    /// Typing the host.
    Editing,
    Checking {
        ssh: String,
        since: Instant,
    },
    /// The check answered for `ssh`: reachable, or not a system the host runs on.
    Checked {
        ssh: String,
        check: ServerCheck,
    },
    /// The check could not reach `ssh`: ssh's own words.
    Failed {
        ssh: String,
        error: String,
    },
    /// Saving to settings; the row takes its place once saved. A save that fails goes back to the check it had.
    Saving {
        since: Instant,
        ssh: String,
        check: ServerCheck,
    },
}

impl Draft {
    /// The pill for this step.
    pub fn pill(&self) -> (&'static str, Tone) {
        match self {
            Draft::Editing => ("Not checked", Tone::Off),
            Draft::Checking { .. } => ("Checking…", Tone::Busy),
            Draft::Checked { check, .. } if check.supported => ("Reachable", Tone::Ok),
            Draft::Checked { .. } => ("Not supported", Tone::Error),
            Draft::Failed { .. } => ("Can't connect", Tone::Error),
            Draft::Saving { .. } => ("Adding…", Tone::Busy),
        }
    }

    /// The draft after the host field changed to `typed`: a result for another host goes.
    pub fn edited(self, typed: &str) -> Draft {
        match self {
            Draft::Checking { ref ssh, .. } | Draft::Checked { ref ssh, .. } | Draft::Failed { ref ssh, .. }
                if ssh != typed =>
            {
                Draft::Editing
            }
            draft => draft,
        }
    }

    /// The check found a host it can add.
    pub fn addable(&self) -> bool {
        matches!(self, Draft::Checked { check, .. } if check.supported)
    }

    /// Cancel may drop it: anything before Adding.
    pub fn cancellable(&self) -> bool {
        !matches!(self, Draft::Saving { .. })
    }
}

impl ServersPage {
    /// "+ Add server": opens the draft row, or `host` filled in and checked at once (a host from ~/.ssh/config).
    pub(super) fn open_draft(&mut self, host: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.draft = Some(Draft::Editing);
        self.save_problem = None;
        self.highlight = None;
        for input in [&self.name, &self.ssh] {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
        if let Some(host) = host {
            self.ssh.update(cx, |state, cx| state.set_value(host, window, cx));
            self.check_draft(cx);
        }
        self.ssh.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    /// Drops the draft: it collapses over COLLAPSE, then goes.
    pub(super) fn cancel_draft(&mut self, cx: &mut Context<Self>) {
        if self.draft_closing || !self.draft.as_ref().is_some_and(Draft::cancellable) {
            return;
        }
        self.draft_closing = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(crate::motion::COLLAPSE).await;
            let _ = this.update(cx, |this, cx| {
                this.draft = None;
                this.draft_closing = false;
                this.save_problem = None;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The host field changed.
    pub(super) fn draft_edited(&mut self, cx: &mut Context<Self>) {
        let typed = self.ssh_value(cx);
        self.draft = self.draft.take().map(|draft| draft.edited(&typed));
        self.save_problem = None;
        // The list matches the new text: a highlight may point past it.
        self.highlight = None;
        cx.notify();
    }

    /// Enter in a field: the step's primary action.
    pub(super) fn draft_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.draft {
            Some(draft) if draft.addable() => self.add(window, cx),
            Some(Draft::Editing | Draft::Failed { .. } | Draft::Checked { .. }) => self.check_draft(cx),
            _ => {}
        }
    }

    pub(super) fn check_draft(&mut self, cx: &mut Context<Self>) {
        let ssh = self.ssh_value(cx);
        if ssh.is_empty() || matches!(self.draft, Some(Draft::Checking { .. } | Draft::Saving { .. })) {
            return;
        }
        self.draft = Some(Draft::Checking {
            ssh: ssh.clone(),
            since: Instant::now(),
        });
        let answer = crate::machines::get().test(&ssh);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(crate::motion::HOLD_OFF).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let answer = answer.await.unwrap_or_else(|_| Err("The check was cancelled.".into()));
            let _ = this.update(cx, |this, cx| {
                // A draft cancelled or edited meanwhile keeps its own step.
                let current = matches!(&this.draft, Some(Draft::Checking { ssh: checking, .. }) if *checking == ssh);
                if current {
                    this.draft = Some(match answer {
                        Ok(check) => Draft::Checked { ssh, check },
                        Err(error) => Draft::Failed { ssh, error },
                    });
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn add(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let ssh = self.ssh_value(cx);
        let Some(Draft::Checked { check, .. }) = self.draft.clone().filter(Draft::addable) else {
            return;
        };
        if self.saving {
            return;
        }
        let name = self.name.read(cx).value().trim().to_string();
        let name = if name.is_empty() { suggested_name(&ssh) } else { name };
        self.draft = Some(Draft::Saving {
            since: Instant::now(),
            ssh: ssh.clone(),
            check,
        });
        self.save(
            move |settings| settings.add_ssh_machine(&name, &ssh).map(|machine| Some(machine.id)),
            cx,
        );
    }

    /// The draft row, first in the list.
    pub(super) fn render_draft(&self, draft: &Draft, palette: Palette, cx: &mut Context<Self>) -> Div {
        let typed = self.ssh_value(cx);
        let title = if typed.is_empty() {
            "New server".to_string()
        } else {
            let name = self.name.read(cx).value().trim().to_string();
            if name.is_empty() { suggested_name(&typed) } else { name }
        };
        let (label, tone) = draft.pill();
        let locked = matches!(draft, Draft::Checking { .. } | Draft::Saving { .. });
        let mut field = ui::input_box(&self.ssh, palette).font_family(ui::MONO);
        if matches!(draft, Draft::Failed { .. }) {
            field = field.border_1().border_color(palette.destructive);
        }
        let results = self.draft_results(draft, palette, cx);
        v_flex()
            .px(px(16.))
            .py(px(14.))
            .gap(px(12.))
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.strong)
                            .child(title),
                    )
                    .child(pill("draft", label, tone, palette)),
            )
            .child(
                ui::field(
                    "SSH host: a Host from ~/.ssh/config, or user@server",
                    div()
                        .capture_key_down(
                            cx.listener(|this, event: &KeyDownEvent, window, cx| this.host_keys(event, window, cx)),
                        )
                        .child(field.when(locked, |field| field.opacity(0.6))),
                    palette,
                )
                .children(self.suggestions(draft, &typed, palette, cx)),
            )
            .child(ui::field(
                "Name in Nexus",
                ui::input_box(&self.name, palette).when(locked, |field| field.opacity(0.6)),
                palette,
            ))
            .when(matches!(draft, Draft::Editing), |column| {
                column.child(sub(
                    "Nexus connects with your own ssh, keys and config, as your terminal does. It needs a key or \
                     ssh-agent, not a password. Linux on x86-64 or arm64.",
                    palette,
                ))
            })
            .when(matches!(draft, Draft::Checking { .. }), |column| {
                column.child(crate::motion::shimmer(
                    "draft-checking",
                    format!("Reaching {typed} over SSH and reading what it runs…"),
                    palette.faint,
                    palette.strong,
                ))
            })
            .child(crate::motion::reveal("draft-results", results.is_some(), results))
            .children(self.save_problem.clone().map(|problem| {
                crate::motion::arrive(
                    ui::error_line(problem.clone(), palette).text_size(px(12.)),
                    ElementId::Name(format!("draft-save-{problem}").into()),
                    4.,
                )
            }))
            .child(self.draft_buttons(draft, &typed, palette, cx))
    }

    /// The hosts from ~/.ssh/config that match what is typed, while typing: a list under the field.
    fn suggestions(&self, draft: &Draft, typed: &str, palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        if !matches!(draft, Draft::Editing) {
            return None;
        }
        let hosts: Vec<AnyElement> = matching_hosts(&self.hosts, typed)
            .into_iter()
            .enumerate()
            .map(|(ix, host)| {
                let picked = host.clone();
                super::super::row::menu_item(
                    SharedString::from(format!("ssh-host-{host}")),
                    host.clone(),
                    false,
                    0,
                    palette,
                )
                .font_family(ui::MONO)
                .text_size(px(12.))
                .when(self.highlight == Some(ix), |item| item.bg(palette.selected))
                .on_click(cx.listener(move |this, _, window, cx| this.pick_host(picked.clone(), window, cx)))
                .into_any_element()
            })
            .collect();
        if hosts.is_empty() {
            return None;
        }
        Some(
            v_flex()
                .mt(px(4.))
                .p(px(4.))
                .rounded(px(10.))
                .border_1()
                .border_color(palette.border)
                .child(
                    div()
                        .px(px(8.))
                        .py(px(2.))
                        .child(ui::label("In your ~/.ssh/config", palette)),
                )
                .children(hosts),
        )
    }

    /// What the check found, as the details' check list.
    fn draft_results(&self, draft: &Draft, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let list = match draft {
            Draft::Checked { ssh, check } | Draft::Saving { ssh, check, .. } => checked_items(ssh, check, palette),
            Draft::Failed { ssh, error } => {
                let (reason, raw) = plain_reason(error);
                let body = v_flex()
                    .child(sub(reason.unwrap_or("ssh could not reach it."), palette))
                    .child(raw_text(raw, palette))
                    .child(sub("Check that this works in a terminal:", palette).pt(px(6.)))
                    .child(command(self, "draft-ssh", &format!("ssh {ssh}"), palette, cx));
                v_flex().child(item(Tone::Error, "draft", "SSH with your key", body, None, palette))
            }
            _ => return None,
        };
        Some(list.into_any_element())
    }

    fn draft_buttons(&self, draft: &Draft, typed: &str, palette: Palette, cx: &mut Context<Self>) -> Div {
        let primary: AnyElement = match draft {
            Draft::Checking { since, .. } => {
                pending_button("draft-primary".into(), "Check", *since, palette).into_any_element()
            }
            Draft::Saving { since, .. } => {
                pending_button("draft-primary".into(), "Add and install", *since, palette).into_any_element()
            }
            draft if draft.addable() && crate::desktop_settings::writable() => {
                ui::primary_button("draft-primary", "Add and install", palette)
                    .on_click(cx.listener(|this, _, window, cx| this.add(window, cx)))
                    .into_any_element()
            }
            Draft::Editing if typed.is_empty() => {
                ui::disabled_button("draft-primary", "Check", palette).into_any_element()
            }
            draft => {
                let label = if matches!(draft, Draft::Editing) {
                    "Check"
                } else {
                    "Check again"
                };
                ui::primary_button("draft-primary", label, palette)
                    .on_click(cx.listener(|this, _, _, cx| this.check_draft(cx)))
                    .into_any_element()
            }
        };
        let note = draft
            .addable()
            .then(|| sub(format!("Adding installs the Nexus host on {typed}."), palette).text_color(palette.faint));
        h_flex()
            .gap(px(8.))
            .child(div().flex_1().min_w(px(0.)).children(note))
            .when(draft.cancellable(), |row| {
                row.child(
                    ui::ghost_button("draft-cancel", "Cancel", palette)
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_draft(cx))),
                )
            })
            .child(primary)
    }
}

/// How many hosts from ~/.ssh/config the list shows.
const SHOWN_HOSTS: usize = 6;

/// The hosts from ~/.ssh/config that match what is typed: all of them while nothing is, and never the host typed.
fn matching_hosts<'a>(hosts: &'a [String], typed: &str) -> Vec<&'a String> {
    hosts
        .iter()
        .filter(|host| typed.is_empty() || (host.contains(typed) && *host != typed))
        .take(SHOWN_HOSTS)
        .collect()
}

/// The highlighted host after ↓ (`down`) or ↑ in a list of `len`: the first or the last from none, wrapping at the
/// ends.
fn step(highlight: Option<usize>, len: usize, down: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match (highlight, down) {
        (None, true) => 0,
        (None, false) => len - 1,
        (Some(at), true) => (at + 1) % len,
        (Some(at), false) => (at + len - 1) % len,
    })
}

impl ServersPage {
    /// A host picked from the list: it fills the field and is checked at once.
    fn pick_host(&mut self, host: String, window: &mut Window, cx: &mut Context<Self>) {
        self.highlight = None;
        self.ssh.update(cx, |state, cx| state.set_value(host, window, cx));
        self.check_draft(cx);
    }

    /// The SSH field's keys while the host list shows: ↓ and ↑ move through it, Enter picks the highlighted host, and
    /// Esc lets go of the highlight. Each key it uses stops there, so the field does not act on it too.
    pub(super) fn host_keys(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.draft, Some(Draft::Editing)) {
            return;
        }
        let typed = self.ssh_value(cx);
        let hosts: Vec<String> = matching_hosts(&self.hosts, &typed).into_iter().cloned().collect();
        match event.keystroke.key.as_str() {
            key @ ("down" | "up") if !hosts.is_empty() => {
                self.highlight = step(self.highlight, hosts.len(), key == "down");
            }
            "enter" => match self.highlight.and_then(|at| hosts.get(at)) {
                Some(host) => self.pick_host(host.clone(), window, cx),
                None => return,
            },
            "escape" if self.highlight.is_some() => self.highlight = None,
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

/// A check that answered: SSH, the system, then Claude Code and Codex.
fn checked_items(ssh: &str, check: &ServerCheck, palette: Palette) -> Div {
    let mut list = v_flex().child(item(
        Tone::Ok,
        "draft-ssh",
        "SSH with your key",
        sub(format!("Reached {ssh}."), palette),
        None,
        palette,
    ));
    list = list.child(if check.supported {
        item(
            Tone::Ok,
            "draft-system",
            &format!("{} {}", check.os, check.arch),
            sub("The Nexus host runs here.", palette),
            None,
            palette,
        )
    } else {
        item(
            Tone::Error,
            "draft-system",
            &format!("{} {}", check.os, check.arch),
            sub("The Nexus host runs on Linux (x86-64 or arm64) for now.", palette),
            None,
            palette,
        )
    });
    for agent in &check.agents {
        let name = agent_name(&agent.agent);
        list = list.child(if agent.installed {
            let version = agent.version.clone().unwrap_or_default();
            item(
                Tone::Ok,
                &agent.agent,
                name,
                sub(format!("{version} is installed.").trim().to_string(), palette),
                None,
                palette,
            )
        } else {
            item(
                Tone::Off,
                &agent.agent,
                name,
                sub("Not installed. You can install it after adding the server.", palette),
                None,
                palette,
            )
        });
    }
    list.children(
        check
            .incomplete
            .clone()
            .map(|incomplete| div().pt(px(8.)).child(sub(incomplete, palette))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn check(supported: bool) -> ServerCheck {
        ServerCheck {
            os: "Linux".into(),
            arch: "x86_64".into(),
            supported,
            nexus_signed_in: false,
            starts_on_boot: None,
            agents: vec![],
            incomplete: None,
        }
    }

    #[test]
    fn each_step_has_one_pill() {
        assert_eq!(Draft::Editing.pill(), ("Not checked", Tone::Off));
        let since = Instant::now();
        assert_eq!(
            Draft::Checking {
                ssh: "vps".into(),
                since
            }
            .pill(),
            ("Checking…", Tone::Busy)
        );
        assert_eq!(
            Draft::Checked {
                ssh: "vps".into(),
                check: check(true)
            }
            .pill(),
            ("Reachable", Tone::Ok)
        );
        assert_eq!(
            Draft::Checked {
                ssh: "vps".into(),
                check: check(false)
            }
            .pill(),
            ("Not supported", Tone::Error)
        );
        assert_eq!(
            Draft::Failed {
                ssh: "vps".into(),
                error: "x".into()
            }
            .pill(),
            ("Can't connect", Tone::Error)
        );
        let saving = Draft::Saving {
            since,
            ssh: "vps".into(),
            check: check(true),
        };
        assert_eq!(saving.pill(), ("Adding…", Tone::Busy));
    }

    #[test]
    fn editing_the_host_drops_a_result_for_another_host() {
        let checked = Draft::Checked {
            ssh: "vps".into(),
            check: check(true),
        };
        assert!(checked.addable());
        assert!(
            matches!(checked.clone().edited("vps"), Draft::Checked { .. }),
            "the same host keeps its result"
        );
        assert!(matches!(checked.edited("vps2"), Draft::Editing));
        let failed = Draft::Failed {
            ssh: "vps".into(),
            error: "x".into(),
        };
        assert!(matches!(failed.edited("other"), Draft::Editing));
        let checking = Draft::Checking {
            ssh: "vps".into(),
            since: Instant::now(),
        };
        assert!(matches!(checking.clone().edited("vps"), Draft::Checking { .. }));
        assert!(
            matches!(checking.edited("other"), Draft::Editing),
            "its answer would be for another host"
        );
    }

    #[test]
    fn the_host_list_matches_what_is_typed() {
        let hosts: Vec<String> = ["kufluid", "kufluid-gpu", "build"].map(String::from).to_vec();
        assert_eq!(matching_hosts(&hosts, "").len(), 3);
        assert_eq!(matching_hosts(&hosts, "kuf"), vec!["kufluid", "kufluid-gpu"]);
        assert_eq!(
            matching_hosts(&hosts, "kufluid"),
            vec!["kufluid-gpu"],
            "never the host typed"
        );
        let many: Vec<String> = (0..10).map(|n| format!("host-{n}")).collect();
        assert_eq!(matching_hosts(&many, "").len(), SHOWN_HOSTS);
    }

    #[test]
    fn the_arrows_move_through_the_list_and_wrap() {
        assert_eq!(step(None, 0, true), None);
        assert_eq!(step(None, 3, true), Some(0));
        assert_eq!(step(None, 3, false), Some(2));
        assert_eq!(step(Some(2), 3, true), Some(0));
        assert_eq!(step(Some(0), 3, false), Some(2));
        assert_eq!(step(Some(1), 3, true), Some(2));
    }

    #[test]
    fn only_a_supported_host_can_be_added_and_adding_cannot_be_cancelled() {
        assert!(
            !Draft::Checked {
                ssh: "mac".into(),
                check: check(false)
            }
            .addable()
        );
        assert!(!Draft::Editing.addable());
        assert!(Draft::Editing.cancellable());
        let saving = Draft::Saving {
            since: Instant::now(),
            ssh: "vps".into(),
            check: check(true),
        };
        assert!(!saving.cancellable());
    }
}
