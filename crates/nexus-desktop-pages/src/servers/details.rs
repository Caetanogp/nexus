//! A server's details in Settings › Servers, under its row's chevron: what Nexus checked there, as a list with one
//! mark each (done, needs you, off, stopped) and at most one action per item. Nexus's sign-in, Claude Code and Codex,
//! and whether the host starts on boot; while the server is offline, also why, and the command to try it yourself.
//!
//! A check reads the server over SSH ([`Probe`]). Checking again keeps the last answer on screen, dimmed, with when it
//! was read: the list never turns into placeholders, so it does not jump.

use nexus_desktop_ui::format::ago_words;
use std::time::Instant;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::local_agents::{LocalAgent, Login};
use nexus_desktop_core::servers::ServerCheck;
use nexus_desktop_core::settings::MachineSetting;
use nexus_remote::machine::Status;

use super::super::ui;
use super::server_row::{dot, pending_button};
use super::state::Tone;
use super::{ServersPage, agent_name, boot_note};
use crate::palette::Palette;

/// How dim the last answer is while the server is read again, or while it is offline.
const STALE: f32 = 0.55;

/// What the page read of one server: the last answer and when, whether a read is on its way, and why the last one
/// failed.
#[derive(Default)]
pub(super) struct Probe {
    pub last: Option<(ServerCheck, Instant)>,
    /// When the read on its way started.
    pub reading: Option<Instant>,
    pub error: Option<SharedString>,
}

impl ServersPage {
    /// Reads what server `id` has. The last answer stays until the new one lands.
    pub(super) fn check(&mut self, id: String, cx: &mut Context<Self>) {
        let answer = crate::machines::get().probe(&id);
        let probe = self.checks.entry(id.clone()).or_default();
        probe.reading = Some(Instant::now());
        probe.error = None;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(crate::motion::HOLD_OFF).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let answer = answer.await.unwrap_or_else(|_| Err("Cancelled.".into()));
            let _ = this.update(cx, |this, cx| {
                let probe = this.checks.entry(id).or_default();
                probe.reading = None;
                match answer {
                    Ok(check) => probe.last = Some((check, Instant::now())),
                    Err(error) => probe.error = Some(crate::machine_view::plain_error(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_details(
        &self,
        server: &MachineSetting,
        status: &Status,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let probe = self.checks.get(&server.id);
        let last = probe.and_then(|probe| probe.last.as_ref());
        let reading = probe.is_none_or(|probe| probe.reading.is_some());
        let connected = matches!(status, Status::Connected { .. });
        let stale = reading || !connected;
        let mut column = v_flex()
            .pl(px(31.))
            .pr(px(16.))
            .pb(px(12.))
            .child(self.details_head(server, status, last, reading, palette, cx));
        if let Status::Unreachable { error, .. } = status {
            column = column.child(connection_item(self, server, error, palette, cx));
        }
        column = column.child(self.nexus_item(server, status, last.map(|(check, _)| check), stale, palette, cx));
        if let Some((check, _)) = last {
            for agent in &check.agents {
                // A server check names Claude Code and Codex (`nexus_remote::probe::AGENTS`), each with its setup.
                let setup = nexus_workbench::event::SessionAgent::parse(&agent.agent)
                    .and_then(|session| nexus_desktop_agents::ui(session).server_setup(&server.ssh));
                if let Some(setup) = setup {
                    column = column.child(dimmed(
                        agent_item(self, agent, &server.name, &setup, palette, cx),
                        stale,
                    ));
                }
            }
            if let Some(starts) = check.starts_on_boot {
                column = column.child(dimmed(self.boot_item(server, starts, palette, cx), stale && !starts));
            }
            if let Some(incomplete) = &check.incomplete {
                column = column.child(
                    div()
                        .pt(px(8.))
                        .child(ui::note(incomplete.clone(), palette).text_size(px(12.))),
                );
            }
        }
        if let Some(error) = probe.and_then(|probe| probe.error.clone()) {
            column = column.child(div().pt(px(8.)).child(crate::motion::arrive(
                ui::error_line(format!("Couldn't check {}: {error}", server.name), palette).text_size(px(12.)),
                ElementId::Name(format!("server-check-error-{}-{error}", server.id).into()),
                4.,
            )));
        }
        column
    }

    /// The details' first line: what the host runs and when it was checked, or the check on its way; and Check again.
    fn details_head(
        &self,
        server: &MachineSetting,
        status: &Status,
        last: Option<&(ServerCheck, Instant)>,
        reading: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = SharedString::from(format!("server-check-{}", server.id));
        let left: AnyElement = if reading {
            crate::motion::shimmer(
                SharedString::from(format!("server-checking-{}", server.id)),
                format!("Checking {}…", server.name),
                palette.faint,
                palette.strong,
            )
            .into_any_element()
        } else {
            div()
                .text_size(px(12.))
                .text_color(palette.faint)
                .child(summary(status, last))
                .into_any_element()
        };
        let since = self.checks.get(&server.id).and_then(|probe| probe.reading);
        let button: AnyElement = match since {
            Some(since) => pending_button(id, "Check again", since, palette).into_any_element(),
            None if reading => pending_button(id, "Check again", Instant::now(), palette).into_any_element(),
            None => {
                let target = server.id.clone();
                ui::ghost_button(id, "Check again", palette)
                    .on_click(cx.listener(move |this, _, _, cx| this.check(target.clone(), cx)))
                    .into_any_element()
            }
        };
        h_flex()
            .min_h(px(36.))
            .gap(px(12.))
            .justify_between()
            .border_t_1()
            .border_color(palette.border)
            .child(div().flex_1().min_w(px(0.)).truncate().child(left))
            .child(button)
    }

    fn nexus_item(
        &self,
        server: &MachineSetting,
        status: &Status,
        check: Option<&ServerCheck>,
        stale: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        // The hello says which organization the host is signed in to; the check says so even while it is offline.
        let org = match status {
            Status::Connected { host, .. } | Status::NeedsUpdate { host, .. } => host.org.clone(),
            _ => None,
        };
        let signed_in = org.is_some() || check.is_some_and(|check| check.nexus_signed_in);
        let connected = matches!(status, Status::Connected { .. });
        if let Some(sign_in) = self.sign_in.as_ref().filter(|sign_in| sign_in.machine == server.id) {
            let body = self.sign_in_body(server, sign_in, palette, cx);
            return item(Tone::Busy, &server.id, "Nexus", body, None, palette);
        }
        let line = if signed_in {
            format!(
                "Signed in{}. Sessions there go through Nexus and count toward your team's budget.",
                org.map(|org| format!(" to {org}")).unwrap_or_default()
            )
        } else if connected {
            format!(
                "Not signed in yet: sessions can't start on {} until it is.",
                server.name
            )
        } else {
            format!(
                "Not signed in yet. You can sign it in once {} is connected.",
                server.name
            )
        };
        let label = if signed_in { "Sign in again" } else { "Sign in" };
        let button_id = SharedString::from(format!("server-sign-in-{}", server.id));
        let can = self.account.is_some() && connected && self.sign_in.is_none();
        let button: AnyElement = match (can, signed_in) {
            (false, _) => ui::disabled_button(button_id, label, palette).into_any_element(),
            (true, true) => {
                let target = server.id.clone();
                ui::ghost_button(button_id, label, palette)
                    .on_click(cx.listener(move |this, _, _, cx| this.start_sign_in(target.clone(), cx)))
                    .into_any_element()
            }
            (true, false) => {
                let target = server.id.clone();
                ui::button(button_id, label, palette)
                    .on_click(cx.listener(move |this, _, _, cx| this.start_sign_in(target.clone(), cx)))
                    .into_any_element()
            }
        };
        let tone = if signed_in { Tone::Ok } else { Tone::Warn };
        let body = v_flex()
            .gap(px(4.))
            .child(sub(line, palette))
            .when(self.ctx.local_workspace, |body| {
                body.child(ui::requires_sign_in(palette))
            });
        dimmed(
            item(tone, &server.id, "Nexus", body, Some(button), palette),
            stale && signed_in,
        )
    }

    /// The device code to approve, and its buttons.
    fn sign_in_body(
        &self,
        server: &MachineSetting,
        sign_in: &super::SignIn,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some((link, code)) = &sign_in.code else {
            return sub(format!("Starting the sign-in on {}…", server.name), palette);
        };
        let link = link.clone();
        v_flex()
            .gap(px(6.))
            .child(sub(
                format!(
                    "Approve this code in the browser window that opened. {} gets its own device, which you can revoke \
                     in Nexus like any other.",
                    server.name
                ),
                palette,
            ))
            .child(crate::motion::arrive(
                div()
                    .font_family(ui::MONO)
                    .text_size(px(20.))
                    .text_color(palette.strong)
                    .child(code.clone()),
                ElementId::Name(format!("server-code-{code}").into()),
                4.,
            ))
            .child(crate::motion::shimmer(
                SharedString::from(format!("server-approval-{}", server.id)),
                "Waiting for approval…",
                palette.faint,
                palette.strong,
            ))
            .child(
                h_flex()
                    .pt(px(4.))
                    .gap(px(8.))
                    .child(
                        ui::button("server-approval-page", "Open approval page", palette)
                            .on_click(move |_, _, cx| crate::external_link::open(&link, cx)),
                    )
                    .child({
                        let code = code.clone();
                        let copied = self.copied("server-copy-code");
                        copy_button("server-copy-code", "Copy code", copied, palette)
                            .h(px(ui::CONTROL_HEIGHT))
                            .px(px(12.))
                            .text_size(px(13.))
                            .on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.copy("server-copy-code".into(), code.clone(), cx)
                                }),
                            )
                    })
                    .child(
                        ui::ghost_button("server-sign-in-cancel", "Cancel", palette)
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_sign_in(cx))),
                    ),
            )
    }

    /// Whether the host starts on boot, and Turn on when it does not.
    fn boot_item(&self, server: &MachineSetting, starts: bool, palette: Palette, cx: &mut Context<Self>) -> Div {
        let tone = if starts { Tone::Ok } else { Tone::Off };
        let body = sub(boot_note(&server.name, starts), palette);
        let id = SharedString::from(format!("server-boot-{}", server.id));
        let button: Option<AnyElement> = match (starts, self.acting.get(&server.id)) {
            (true, _) => None,
            (false, Some(since)) => Some(pending_button(id, "Turn on", *since, palette).into_any_element()),
            (false, None) => {
                let target = server.id.clone();
                Some(
                    ui::button(id, "Turn on", palette)
                        .on_click(cx.listener(move |this, _, _, cx| this.start_on_boot(target.clone(), cx)))
                        .into_any_element(),
                )
            }
        };
        item(tone, &server.id, "Start on boot", body, button, palette)
    }
}

/// While the server is offline: what ssh said, and the command to try it in a terminal.
fn connection_item(
    page: &ServersPage,
    server: &MachineSetting,
    error: &str,
    palette: Palette,
    cx: &mut Context<ServersPage>,
) -> Div {
    let (_, raw) = crate::machine_view::plain_reason(error);
    let body = v_flex()
        .child(sub("ssh said:", palette))
        .child(raw_text(raw, palette))
        .child(sub("Check that this works in a terminal:", palette).pt(px(6.)))
        .child(command(
            page,
            &format!("ssh-{}", server.id),
            &format!("ssh {}", server.ssh),
            palette,
            cx,
        ));
    item(Tone::Off, &server.id, "Connection", body, None, palette)
}

/// Claude Code or Codex on the server: installed and how it is signed in, or the command to install it there.
fn agent_item(
    page: &ServersPage,
    agent: &LocalAgent,
    server: &str,
    setup: &nexus_desktop_agents::ServerSetup,
    palette: Palette,
    cx: &mut Context<ServersPage>,
) -> Div {
    let name = agent_name(&agent.agent);
    // A server check names Claude Code and Codex only (`nexus_remote::probe::AGENTS`).
    let plan =
        nexus_client::agent_entries::Agent::parse(&agent.agent).map_or("Claude", |agent| agent.entry().identity.plan);
    if !agent.installed {
        let body = v_flex()
            .child(sub(
                format!("Not installed on {server}. Run this in your terminal to install it there:"),
                palette,
            ))
            .child(command(
                page,
                &format!("install-{}", agent.agent),
                &setup.install,
                palette,
                cx,
            ));
        return item(Tone::Warn, &agent.agent, name, body, None, palette);
    }
    let status = match agent.login {
        Some(Login::Plan) => format!(
            "signed in to your {plan} plan{}",
            agent.plan.as_ref().map(|plan| format!(" ({plan})")).unwrap_or_default()
        ),
        Some(Login::ApiKey) => "signed in with an API key".into(),
        Some(Login::SignedOut) => format!("not signed in to a {plan} plan"),
        _ => "sign-in unknown".into(),
    };
    let version = agent
        .version
        .as_ref()
        .map(|version| format!("{version}, "))
        .unwrap_or_default();
    let body = v_flex()
        .child(sub(
            format!(
                "{version}{status}. Through Nexus it needs no sign-in of its own; a session on your own plan does."
            ),
            palette,
        ))
        .when(agent.login != Some(Login::Plan), |body| {
            body.child(sub(setup.how, palette).pt(px(6.))).child(command(
                page,
                &format!("login-{}", agent.agent),
                &setup.login,
                palette,
                cx,
            ))
        });
    item(Tone::Ok, &agent.agent, name, body, None, palette)
}

/// One item: its mark, its title over `body`, and at most one action at the right.
pub(super) fn item(tone: Tone, key: &str, title: &str, body: Div, action: Option<AnyElement>, palette: Palette) -> Div {
    let mark: AnyElement = match tone {
        Tone::Ok => ui::icon(Lucide::Check, Palette::success())
            .size(px(14.))
            .into_any_element(),
        tone => dot(&format!("detail-{key}-{title}"), tone, palette).into_any_element(),
    };
    h_flex()
        .items_start()
        .gap(px(12.))
        .py(px(10.))
        .border_t_1()
        .border_color(palette.border)
        .child(
            h_flex()
                .flex_none()
                .size(px(16.))
                .mt(px(1.))
                .justify_center()
                .child(mark),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.foreground)
                        .child(title.to_string()),
                )
                .child(body),
        )
        .children(action.map(|action| div().flex_none().child(action)))
}

/// An item's line of text.
pub(super) fn sub(text: impl Into<SharedString>, palette: Palette) -> Div {
    div().text_size(px(12.)).text_color(palette.muted).child(text.into())
}

/// An error's own words, in mono.
pub(super) fn raw_text(text: &str, palette: Palette) -> Div {
    div()
        .text_size(px(11.5))
        .font_family(ui::MONO)
        .text_color(palette.faint)
        .child(text.to_string())
}

fn dimmed(row: Div, dim: bool) -> Div {
    row.when(dim, |row| row.opacity(STALE))
}

/// A command to run in a terminal, in a code well with Copy. Copy answers "Copied" for a moment (`ServersPage::copy`).
pub(super) fn command(
    page: &ServersPage,
    id: &str,
    text: &str,
    palette: Palette,
    cx: &mut Context<ServersPage>,
) -> Div {
    let key = format!("copy-{id}");
    let copied = page.copied(&key);
    let text_copy = text.to_string();
    h_flex()
        .mt(px(6.))
        .gap(px(8.))
        .pl(px(10.))
        .pr(px(4.))
        .py(px(4.))
        .rounded(px(8.))
        .border_1()
        .border_color(palette.border)
        .bg(palette.hover)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .font_family(ui::MONO)
                .text_size(px(12.))
                .text_color(palette.foreground)
                .child(text.to_string()),
        )
        .child(
            copy_button(&key, "Copy", copied, palette)
                .on_click(cx.listener(move |this, _, _, cx| this.copy(key.clone(), text_copy.clone(), cx))),
        )
}

/// A small Copy button that reads "Copied", with a check, while `copied`.
pub(super) fn copy_button(key: &str, label: &'static str, copied: bool, palette: Palette) -> Stateful<Div> {
    ui::focusable(h_flex().id(SharedString::from(key.to_string())), palette)
        .flex_none()
        .h(px(24.))
        .px(px(8.))
        .gap(px(4.))
        .justify_center()
        .rounded(px(crate::tokens::radius::CONTROL))
        .bg(if palette.dark { palette.selected } else { palette.hover })
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.foreground)
        .cursor_pointer()
        .hover(|style| style.bg(ui::thumb(palette)))
        .when(copied, |button| {
            button.child(ui::icon(Lucide::Check, Palette::success()).size(px(12.)))
        })
        .child(if copied { "Copied" } else { label })
}

/// The details' first line at rest: "Nexus host 0.11.0 · Linux x86_64 · checked 2 min ago".
fn summary(status: &Status, last: Option<&(ServerCheck, Instant)>) -> String {
    let host = match status {
        Status::Connected { host, .. } | Status::NeedsUpdate { host, .. } => {
            Some(format!("Nexus host {}", host.version))
        }
        _ => None,
    };
    let system = last.map(|(check, _)| format!("{} {}", check.os, check.arch));
    let when = last.map(|(_, at)| format!("checked {}", ago_words(at.elapsed())));
    let parts: Vec<String> = [host, system, when].into_iter().flatten().collect();
    if parts.is_empty() {
        "Not checked yet".into()
    } else {
        parts.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_summary_names_what_it_knows() {
        assert_eq!(summary(&Status::Closed, None), "Not checked yet");
        let check = ServerCheck {
            os: "Linux".into(),
            arch: "x86_64".into(),
            supported: true,
            nexus_signed_in: true,
            starts_on_boot: None,
            agents: vec![],
            incomplete: None,
        };
        let line = summary(&Status::Closed, Some(&(check, Instant::now())));
        assert_eq!(line, "Linux x86_64 · checked just now");
    }
}
