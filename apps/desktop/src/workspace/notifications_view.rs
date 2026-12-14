//! Settings › Notifications, the part this computer keeps (`settings.json`, `nexus_desktop_core::notify_rules`): the
//! pause and "Send a test", "Your work" (Sessions and a switch per moment, servers, the Assistant) and the muted
//! sessions. The organization's table is `settings_view.rs`'s `render_channels`, with this computer's column from
//! here ([`ThisComputer::cell`]).
//!
//! [`ThisComputer`] owns this state and its changes. `Workspace` only hosts it: a click saves through
//! [`ThisComputer::change`], then marks the row in the settings shell.
//!
//! While the Nexus app runs it owns `settings.json`: every control here is read-only, with the reason above.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_core::notify::Moment;
use nexus_desktop_core::notify_rules::{self, PullLevel, UNTIL_RESUMED};
use nexus_desktop_core::settings::Settings;

use super::super::Workspace;
use super::super::settings_shell::RowStatus;
use super::{card_head, error_line, note};
use crate::pages::ui;
use crate::palette::Palette;

/// An hour, and a working day, in milliseconds: the pause's lengths.
const HOUR_MS: i64 = 60 * 60 * 1000;
const PAUSES: [(&str, &str, i64); 3] = [
    ("pause-hour", "1 hour", HOUR_MS),
    ("pause-day", "8 hours", 8 * HOUR_MS),
    ("pause-resume", "Until I resume", UNTIL_RESUMED),
];
/// The pull request levels, as their chips say them.
const PULL_LEVELS: [(&str, &str, PullLevel); 3] = [
    ("pull-untaken", "Only what the agent didn't take", PullLevel::Untaken),
    ("pull-every", "Every change", PullLevel::Every),
    ("pull-off", "Off", PullLevel::Off),
];
/// How far a moment's row sits in from "Sessions", the switch above it.
const SUB_INDENT: f32 = 28.;

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// When a pause ends, as the pause row says it: "until you resume", a time today, or a day and a time.
pub(super) fn pause_end(until: i64, now: i64) -> String {
    if until == UNTIL_RESUMED {
        return "Paused until you resume".into();
    }
    let at = |ms: i64| chrono::DateTime::from_timestamp_millis(ms).map(|at| at.with_timezone(&chrono::Local));
    match (at(until), at(now)) {
        (Some(end), Some(now)) if end.date_naive() == now.date_naive() => {
            format!("Paused until {}", end.format("%H:%M"))
        }
        (Some(end), _) => format!("Paused until {}", end.format("%a %H:%M")),
        _ => "Paused".into(),
    }
}

/// "Saving…" or "Saved" beside a control, from the settings shell (`settings_shell.rs`'s `row_status_tag`).
pub(in crate::workspace) type StatusTag<'a> = &'a dyn Fn(&'static str) -> Option<Div>;

/// A click handler that saves `change` to this computer's settings and, once saved, marks `anchor` in the settings
/// shell.
fn save<E: ?Sized>(
    anchor: &'static str,
    change: impl Fn(&mut Settings) + 'static,
    cx: &mut Context<Workspace>,
) -> impl Fn(&E, &mut Window, &mut App) + 'static {
    cx.listener(
        move |this, _, _, cx| match this.settings.this_computer.change(&change) {
            Some(true) => this.set_row_status(anchor, RowStatus::Saved(std::time::Instant::now()), cx),
            Some(false) => cx.notify(),
            None => {}
        },
    )
}

/// This computer's notification settings (`notify_rules`), as `settings.json` last said, and why a change did not
/// save.
#[derive(Default)]
pub(in crate::workspace) struct ThisComputer {
    settings: Settings,
    note: Option<SharedString>,
}

impl ThisComputer {
    /// Reads `settings.json` again and forgets the last failure, as the page opens.
    pub(in crate::workspace) fn load(&mut self) {
        self.settings = crate::desktop_settings::load();
        self.note = None;
    }

    /// Saves a change to this computer's notification settings, as the Nexus app does. `None` while the Nexus app
    /// owns the file: nothing changes. Otherwise whether it saved; when not, the note says why.
    pub(in crate::workspace) fn change(&mut self, change: impl FnOnce(&mut Settings)) -> Option<bool> {
        if !crate::desktop_settings::writable() {
            return None;
        }
        match crate::desktop_settings::update(|settings| {
            change(settings);
            Ok(())
        }) {
            Ok((saved, ())) => {
                self.settings = saved;
                self.note = None;
                Some(true)
            }
            // The controls keep the saved values; the line says why the change was not kept.
            Err(error) => {
                self.note = Some(error.into());
                Some(false)
            }
        }
    }

    /// "Pause notifications" with its lengths, or how long the pause holds with Resume; and "Send a test".
    fn render_pause(
        &self,
        locked: bool,
        tag: StatusTag,
        palette: Palette,
        cx: &mut Context<Workspace>,
    ) -> impl IntoElement {
        let now = now_ms();
        let rules = &self.settings.notification_rules;
        let test = ui::button("settings-notify-test", "Send a test", palette)
            .on_click(cx.listener(|_, _, _, _| crate::notify::test()));
        let row = ui::card_row()
            .child(
                ui::setting_lines(
                    "Pause notifications",
                    "Everything on this computer goes quiet until then.",
                    palette,
                )
                .flex_1(),
            )
            .children(tag("notify-pause"))
            .child(test);
        let row = match rules.paused_until.filter(|_| rules.paused(now)) {
            Some(until) => row.child(ui::setting_detail(pause_end(until, now), palette)).child(
                ui::primary_button("settings-notify-resume", "Resume", palette).when(!locked, |button| {
                    button.on_click(save(
                        "notify-pause",
                        |settings| settings.notification_rules.paused_until = None,
                        cx,
                    ))
                }),
            ),
            None => row.children(PAUSES.map(|(id, label, length)| {
                ui::chip(
                    SharedString::from(format!("settings-notify-{id}")),
                    label,
                    false,
                    palette,
                )
                .when(!locked, |chip| {
                    chip.on_click(save(
                        "notify-pause",
                        move |settings| {
                            let until = if length == UNTIL_RESUMED {
                                length
                            } else {
                                now_ms() + length
                            };
                            settings.notification_rules.paused_until = Some(until)
                        },
                        cx,
                    ))
                })
            })),
        };
        ui::card_frame(palette).mt(px(16.)).child(row)
    }

    /// "Your work": Sessions, a switch per moment under it, servers, and the Assistant in its own card.
    fn render_your_work(
        &self,
        locked: bool,
        tag: StatusTag,
        palette: Palette,
        cx: &mut Context<Workspace>,
    ) -> impl IntoElement {
        let settings = &self.settings;
        let rules = &settings.notification_rules;
        let sessions_on = notify_rules::sessions_on(settings);
        let sessions = notify_switch(
            "notify-sessions",
            "Sessions",
            "Code sessions here and on your servers. Not the one you're looking at.",
            sessions_on,
            locked,
            tag,
            palette,
            cx,
            |settings| settings.session_notifications = Some(!notify_rules::sessions_on(settings)),
        );
        // Under "Sessions": off, they read as off and do not move.
        let sub_locked = locked || !sessions_on;
        let moment = |anchor, title, detail, on: bool, change: fn(&mut Settings), cx: &mut Context<Workspace>| {
            notify_switch(anchor, title, detail, on, sub_locked, tag, palette, cx, change).pl(px(16. + SUB_INDENT))
        };
        let needs_you = moment(
            "notify-needs-you",
            "Needs you",
            "Approvals, questions, secret requests and browser control.",
            rules.moment_on(Moment::NeedsYou),
            |settings| {
                let rules = &mut settings.notification_rules;
                rules.needs_you = Some(!rules.moment_on(Moment::NeedsYou));
            },
            cx,
        );
        let finished = moment(
            "notify-finished",
            "Finished",
            "A turn ends.",
            rules.moment_on(Moment::Finished),
            |settings| {
                let rules = &mut settings.notification_rules;
                rules.finished = Some(!rules.moment_on(Moment::Finished));
            },
            cx,
        );
        let errors = moment(
            "notify-errors",
            "Errors",
            "A turn stops with an error, or a hook fails.",
            rules.moment_on(Moment::Error),
            |settings| {
                let rules = &mut settings.notification_rules;
                rules.errors = Some(!rules.moment_on(Moment::Error));
            },
            cx,
        );
        let servers = moment(
            "notify-servers",
            "Sessions on your servers",
            "The same moments, from your other computers.",
            rules.servers_on(),
            |settings| {
                let rules = &mut settings.notification_rules;
                rules.servers = Some(!rules.servers_on());
            },
            cx,
        );
        let assistant = notify_switch(
            "notify-assistant",
            "Nexus",
            "An answer or an approval waits. Never the answer's words.",
            notify_rules::assistant_on(settings),
            locked,
            tag,
            palette,
            cx,
            |settings| settings.notification_rules.assistant = Some(!notify_rules::assistant_on(settings)),
        );
        let rule = || ui::card_rule(palette).ml(px(16. + SUB_INDENT));
        v_flex()
            .child(card_head(
                "Your work",
                Lucide::Laptop,
                "Saved on this computer",
                palette,
            ))
            .child(
                ui::card_frame(palette)
                    .child(sessions)
                    .child(ui::card_rule(palette))
                    .child(needs_you)
                    .child(rule())
                    .child(finished)
                    .child(rule())
                    .child(errors)
                    .child(rule())
                    .child(self.render_pull_level(sub_locked, tag, palette, cx))
                    .child(rule())
                    .child(servers),
            )
            .child(ui::card_frame(palette).mt(px(12.)).child(assistant))
    }

    /// "Pull requests": which changes notify, as three chips.
    fn render_pull_level(&self, locked: bool, tag: StatusTag, palette: Palette, cx: &mut Context<Workspace>) -> Div {
        let level = self.settings.notification_rules.pull_level();
        ui::card_row()
            .pl(px(16. + SUB_INDENT))
            .child(
                ui::setting_lines(
                    "Pull requests",
                    "A check fails, a review asks for changes, or a conflict appears.",
                    palette,
                )
                .flex_1(),
            )
            .children(tag("notify-pull"))
            .child(
                h_flex()
                    .flex_none()
                    .gap(px(6.))
                    .children(PULL_LEVELS.map(|(id, label, choice)| {
                        ui::chip(
                            SharedString::from(format!("settings-notify-{id}")),
                            label,
                            level == choice,
                            palette,
                        )
                        .when(locked, |chip| chip.opacity(0.5))
                        .when(!locked && level != choice, |chip| {
                            chip.on_click(save(
                                "notify-pull",
                                move |settings| settings.notification_rules.pull_requests = Some(choice),
                                cx,
                            ))
                        })
                    })),
            )
    }

    /// The organization table's "This computer" cell for `group`: on unless the person turned the group off here. It
    /// reaches this computer through Push, so with the group's Push off the cell is off and does not move.
    pub(in crate::workspace) fn cell(
        &self,
        group: &'static str,
        push_off: bool,
        palette: Palette,
        cx: &mut Context<Workspace>,
    ) -> AnyElement {
        let locked = !crate::desktop_settings::writable() || push_off;
        let on = !push_off && notify_rules::organization_on(&self.settings, group);
        let switch = ui::switch(
            SharedString::from(format!("notify-{group}-computer")),
            on,
            locked,
            palette,
        );
        if push_off {
            return switch
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(
                        "This computer gets these through Push: turn Push on first",
                    )
                    .build(window, cx)
                })
                .into_any_element();
        }
        switch
            .when(!locked, |switch| {
                switch.on_click(save(
                    "channels",
                    move |settings| {
                        let on = notify_rules::organization_on(settings, group);
                        notify_rules::set_organization(settings, &organization_groups(), group, !on);
                    },
                    cx,
                ))
            })
            .into_any_element()
    }

    /// "Muted sessions": each session muted from its notification, with Unmute. None while none is muted.
    pub(in crate::workspace) fn render_muted(
        &self,
        locked: bool,
        palette: Palette,
        cx: &mut Context<Workspace>,
    ) -> Option<Div> {
        let muted = &self.settings.notification_rules.muted;
        if muted.is_empty() {
            return None;
        }
        let mut card = ui::card_frame(palette);
        for (ix, session) in muted.iter().enumerate() {
            if ix > 0 {
                card = card.child(ui::card_rule(palette));
            }
            let id = session.id.clone();
            let when = chrono::DateTime::from_timestamp_millis(session.at)
                .map(|at| at.with_timezone(&chrono::Local).format("%b %-d, %H:%M").to_string())
                .unwrap_or_default();
            card = card.child(
                ui::card_row()
                    .child(
                        ui::setting_lines(
                            session.title.clone(),
                            format!("Muted {when}. Moments that need you still notify."),
                            palette,
                        )
                        .flex_1(),
                    )
                    .child(
                        ui::button(SharedString::from(format!("settings-unmute-{ix}")), "Unmute", palette).when(
                            !locked,
                            |button| {
                                button.on_click(save(
                                    "notify-muted",
                                    move |settings| settings.notification_rules.unmute(&id),
                                    cx,
                                ))
                            },
                        ),
                    ),
            );
        }
        Some(
            v_flex()
                .child(card_head(
                    "Muted sessions",
                    Lucide::Laptop,
                    "Saved on this computer",
                    palette,
                ))
                .child(card),
        )
    }

    /// This computer's part of the page: the read-only reason while the Nexus app owns it, the pause, "Your work",
    /// and why a change was not kept.
    pub(in crate::workspace) fn render(
        &self,
        tag: StatusTag,
        palette: Palette,
        cx: &mut Context<Workspace>,
    ) -> impl IntoElement {
        let locked = !crate::desktop_settings::writable();
        v_flex()
            .when(locked, |column| {
                column.child(
                    note(
                        "Read-only while the Nexus app runs: it owns this computer's settings. Take over in Computer to \
                         change them here.",
                        palette,
                    )
                    .mt(px(16.)),
                )
            })
            .child(self.render_pause(locked, tag, palette, cx))
            .child(self.render_your_work(locked, tag, palette, cx))
            .when_some(self.note.clone(), |column, error| {
                column.child(error_line(error, palette).mt(px(8.)))
            })
    }
}

/// One switch of this computer's: its name and what it covers, its save status and the switch, which saves `change`.
#[allow(clippy::too_many_arguments)]
fn notify_switch(
    anchor: &'static str,
    title: &'static str,
    detail: &'static str,
    on: bool,
    locked: bool,
    tag: StatusTag,
    palette: Palette,
    cx: &mut Context<Workspace>,
    change: fn(&mut Settings),
) -> Div {
    ui::card_row()
        .child(ui::setting_lines(title, detail, palette).flex_1())
        .children(tag(anchor))
        .child(
            ui::switch(SharedString::from(format!("settings-{anchor}")), on, locked, palette)
                .when(!locked, |switch| switch.on_click(save(anchor, change, cx))),
        )
}

/// The organization's groups, without the person's own sessions (Gateway's `my_sessions`, which this computer
/// notifies on its own).
pub(super) fn organization_groups() -> Vec<&'static str> {
    crate::settings::GROUPS
        .iter()
        .map(|(group, _)| *group)
        .filter(|group| *group != "my_sessions")
        .collect()
}

#[cfg(test)]
mod tests {
    // Not a glob: `gpui_kit::*` brings its own `test` attribute.
    use super::{UNTIL_RESUMED, organization_groups, pause_end};

    #[test]
    fn a_pause_says_when_it_ends() {
        assert_eq!(pause_end(UNTIL_RESUMED, 0), "Paused until you resume");
        let now = chrono::Local::now();
        let later = now + chrono::Duration::minutes(1);
        let said = pause_end(later.timestamp_millis(), now.timestamp_millis());
        assert!(said.starts_with("Paused until "), "{said}");
        assert!(!organization_groups().contains(&"my_sessions"));
    }
}
