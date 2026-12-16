//! Settings › Keep awake: whether agents' work keeps this computer awake, the general rules that apply to every
//! activity (the display, and later power rules such as battery), how long one piece of work may hold it, and which
//! activities count, and Remote control's own rule. Below them, what holds the computer now, with Let it sleep. The worker applies each saved change
//! at once (`nexus_desktop_keep_awake::configure`, through `DeviceCtx::settings_saved`).

use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::{Disableable, Side, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_core::keep_awake::{KeepAwake, LIMIT_CHOICES, limit_label};
use nexus_desktop_core::settings::Settings;
use nexus_workbench::awake::Activity;

use super::desktop_app::{read_only_note, save_settings};
use super::{DeviceCtx, palette, ui};
use crate::desktop_settings::Changed;
use crate::palette::Palette;
#[cfg(test)]
use nexus_desktop_keep_awake::Kept;
use nexus_desktop_keep_awake::Status;

#[cfg(test)]
#[path = "keep_awake_tests.rs"]
mod tests;

/// How often the page reads what holds the computer now.
const REFRESH: Duration = Duration::from_secs(2);

/// The activities, in the page's order, with their name and what they cover.
const SCOPE: [(Activity, &str, &str); 5] = [
    (
        Activity::Turn,
        "Turns and approvals",
        "An agent answering, or waiting for your answer.",
    ),
    (
        Activity::Command,
        "Background commands",
        "Commands an agent left running after its turn, and shared-terminal commands.",
    ),
    (
        Activity::Wakeup,
        "Scheduled wake-ups",
        "An agent waiting to check back on CI or a deploy, until 3 minutes past its time.",
    ),
    (
        Activity::Subagent,
        "Background sub-agents",
        "Sub-agents still working after their parent's turn.",
    ),
    (
        Activity::Linked,
        "Subsessions",
        "A parent waiting on subsessions it started.",
    ),
];

/// A longest-hold limit: its name, what it caps, and its field in the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Limit {
    Task,
    Session,
    Total,
}

impl Limit {
    const ALL: [Limit; 3] = [Limit::Task, Limit::Session, Limit::Total];

    fn label(self) -> &'static str {
        match self {
            Limit::Task => "Each command or background task",
            Limit::Session => "Each session",
            Limit::Total => "All work together",
        }
    }

    fn detail(self) -> &'static str {
        match self {
            Limit::Task => "A background command or sub-agent that runs this long lets the computer sleep.",
            Limit::Session => "A session that has held the computer this long, across its activities, lets it sleep.",
            Limit::Total => "The computer may sleep once it has been held this long without a break.",
        }
    }

    fn get(self, options: &KeepAwake) -> u32 {
        match self {
            Limit::Task => options.task_minutes,
            Limit::Session => options.session_minutes,
            Limit::Total => options.total_minutes,
        }
    }

    fn set(self, options: &mut KeepAwake, minutes: u32) {
        match self {
            Limit::Task => options.task_minutes = minutes,
            Limit::Session => options.session_minutes = minutes,
            Limit::Total => options.total_minutes = minutes,
        }
    }
}

/// The line Settings › App shows under its Keep awake row: what is on, in a few words.
pub(super) fn summary(settings: &Settings) -> String {
    if !settings.keeps_awake() {
        return "Off: the computer follows its own sleep settings.".into();
    }
    let options = settings.keep_awake_options();
    let on: Vec<&str> = SCOPE
        .iter()
        .filter(|(activity, ..)| options.counts(*activity))
        .map(|(_, label, _)| *label)
        .collect();
    match on.len() {
        0 => "On, but no activity counts. Choose them in Keep awake.".into(),
        n if n == SCOPE.len() => "On for all agent work. Choose what counts and for how long in Keep awake.".into(),
        _ => format!(
            "On for {}. Choose what counts and for how long in Keep awake.",
            on.join(", ").to_lowercase()
        ),
    }
}

pub(super) fn build(device: DeviceCtx, window: &mut Window, cx: &mut App) -> Option<AnyView> {
    let view = cx.new(|cx| {
        let mut page = KeepAwakePage {
            device: None,
            settings: Settings::default(),
            status: nexus_desktop_keep_awake::status(),
            saving: false,
            problem: None,
            _subscriptions: Vec::new(),
        };
        page._subscriptions.push(
            cx.observe_global_in::<Changed>(window, |this: &mut KeepAwakePage, _, cx| {
                if this.device.is_some() && !this.saving {
                    this.settings = cx.global::<Changed>().settings.clone();
                    cx.notify();
                }
            }),
        );
        let read_revision = Changed::revision(cx);
        cx.spawn_in(window, async move |this, cx| {
            let settings = cx
                .background_executor()
                .spawn(async { crate::desktop_settings::load() })
                .await;
            this.update(cx, |this, cx| {
                this.settings = cx
                    .try_global::<Changed>()
                    .filter(|changed| changed.revision > read_revision)
                    .map(|changed| changed.settings.clone())
                    .unwrap_or(settings);
                this.device = Some(device);
                cx.notify();
            })
            .ok();
        })
        .detach();
        // What holds the computer changes on its own: read it while the page is open.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH).await;
                let status = nexus_desktop_keep_awake::status();
                if this
                    .update(cx, |this, cx| {
                        this.status = status;
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        page
    });
    Some(view.into())
}

struct KeepAwakePage {
    device: Option<DeviceCtx>,
    settings: Settings,
    status: Status,
    saving: bool,
    problem: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl KeepAwakePage {
    fn locked(&self) -> bool {
        self.device.is_none() || self.saving || !crate::desktop_settings::writable()
    }

    fn save(&mut self, change: impl FnOnce(&mut Settings) + Send + 'static, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let Some(device) = self.device.as_ref() else { return };
        self.saving = true;
        self.problem = None;
        save_settings(
            device,
            cx,
            move |settings| {
                change(settings);
                Ok(())
            },
            |this, result, cx| {
                this.saving = false;
                match result {
                    Ok((settings, ())) => this.settings = settings,
                    Err(error) => this.problem = Some(error),
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    fn change_options(&mut self, change: impl FnOnce(&mut KeepAwake) + Send + 'static, cx: &mut Context<Self>) {
        self.save(
            move |settings| {
                let mut options = settings.keep_awake_options();
                change(&mut options);
                settings.keep_awake_options = Some(options);
            },
            cx,
        );
    }

    fn switch(
        &self,
        id: &'static str,
        on: bool,
        locked: bool,
        change: impl Fn(&mut Settings, bool) + Copy + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        ui::switch(id, on, locked, palette(cx)).when(!locked, |toggle| {
            toggle.on_click(cx.listener(move |this, _, _, cx| this.save(move |settings| change(settings, !on), cx)))
        })
    }

    /// The dropdown that picks a limit: the page's choices, and the file's own value when it is not one of them.
    fn limit_picker(&self, limit: Limit, locked: bool, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let current = limit.get(&self.settings.keep_awake_options());
        let page = cx.entity().downgrade();
        Button::new(SharedString::from(format!("keep-awake-limit-{limit:?}")))
            .ghost()
            .compact()
            .dropdown_caret(true)
            .disabled(locked)
            .h(px(28.))
            .px(px(10.))
            .rounded(px(8.))
            .bg(palette.hover)
            .text_size(px(13.))
            .label(limit_label(current))
            .accessibility_label(limit.label())
            .dropdown_menu(move |mut menu, _, _| {
                menu = menu.check_side(Side::Right).min_w(px(180.));
                let mut choices = LIMIT_CHOICES.to_vec();
                if !choices.contains(&current) {
                    choices.insert(0, current);
                }
                for minutes in choices {
                    let page = page.clone();
                    menu = menu.item(
                        PopupMenuItem::new(limit_label(minutes))
                            .checked(minutes == current)
                            .on_click(move |_, _, cx| {
                                if let Some(page) = page.upgrade() {
                                    page.update(cx, |page, cx| {
                                        page.change_options(move |options| limit.set(options, minutes), cx);
                                    });
                                }
                            }),
                    );
                }
                menu
            })
            .into_any_element()
    }

    fn field(&self, anchor: &'static str, row: Div, cx: &mut Context<Self>) -> AnyElement {
        match &self.device {
            Some(device) => device.settings_fields.field(anchor, row, None, cx).into_any_element(),
            None => row.into_any_element(),
        }
    }

    /// `field` for a row of a card, at `edge` of it.
    fn card_field(&self, anchor: &'static str, row: Div, edge: ui::CardEdge, cx: &mut Context<Self>) -> AnyElement {
        match &self.device {
            Some(device) => device
                .settings_fields
                .card_field(anchor, row, None, edge, cx)
                .into_any_element(),
            None => row.into_any_element(),
        }
    }

    fn now_card(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let status = &self.status;
        let now = nexus_workbench::now_ms();
        let remote = status
            .remote_control
            .then(|| "Remote control is on, and it keeps this computer awake".to_string());
        let (head, dot, lines): (&str, Hsla, Vec<String>) = if status.kept.is_empty()
            && let Some(remote) = remote
        {
            ("Awake now", Palette::success(), vec![remote])
        } else if !status.on {
            ("Off", palette.icon, Vec::new())
        } else if status.kept.is_empty() {
            ("The computer may sleep: nothing holds it now", palette.icon, Vec::new())
        } else {
            (
                "Awake now",
                Palette::success(),
                status
                    .kept
                    .iter()
                    .map(|kept| nexus_desktop_keep_awake::describe(kept, now))
                    .collect(),
            )
        };
        let release = (!status.kept.is_empty()).then(|| {
            ui::button("keep-awake-let-it-sleep", "Let it sleep", palette).on_click(cx.listener(|this, _, _, cx| {
                nexus_desktop_keep_awake::let_it_sleep();
                this.status.kept.clear();
                cx.notify();
            }))
        });
        ui::group(
            [Some(
                ui::card_row()
                    .items_start()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(4.))
                            .child(ui::status(head, dot, palette))
                            .children(lines.into_iter().map(|line| ui::setting_detail(line, palette))),
                    )
                    .children(release)
                    .into_any_element(),
            )],
            palette,
        )
    }
}

impl Render for KeepAwakePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(cx);
        let options = self.settings.keep_awake_options();
        let master = self.settings.keeps_awake();
        let locked = self.locked();
        let inner = locked || !master;

        let general = ui::group(
            [
                Some(self.card_field(
                    "keep-awake",
                    ui::setting_row(
                        "Keep this computer awake while agents work",
                        "Manual locks, closing the lid and system policies still apply.",
                        self.switch("keep-awake-switch", master, locked, |s, on| s.keep_awake = Some(on), cx),
                        palette,
                    ),
                    ui::CardEdge::TOP,
                    cx,
                )),
                Some(self.card_field(
                    "keep-awake-display",
                    ui::setting_row(
                        "Keep the display on",
                        "Off: the screen may dim and lock, and the computer stays awake.",
                        self.switch(
                            "keep-awake-display",
                            options.display,
                            inner,
                            |s, on| {
                                let mut options = s.keep_awake_options();
                                options.display = on;
                                s.keep_awake_options = Some(options);
                            },
                            cx,
                        ),
                        palette,
                    ),
                    ui::CardEdge::BOTTOM,
                    cx,
                )),
            ],
            palette,
        );
        let limits = ui::group(
            Limit::ALL.map(|limit| {
                Some(
                    ui::setting_row(
                        limit.label(),
                        limit.detail(),
                        self.limit_picker(limit, inner, palette, cx),
                        palette,
                    )
                    .into_any_element(),
                )
            }),
            palette,
        );
        let mut scope_rows: Vec<Option<AnyElement>> = SCOPE
            .iter()
            .map(|(activity, label, detail)| {
                let activity = *activity;
                let toggle = ui::switch(
                    SharedString::from(format!("keep-awake-scope-{activity:?}")),
                    options.counts(activity),
                    inner,
                    palette,
                )
                .when(!inner, |toggle| {
                    let on = options.counts(activity);
                    toggle.on_click(cx.listener(move |this, _, _, cx| {
                        this.change_options(move |options| options.set_counts(activity, !on), cx)
                    }))
                });
                Some(ui::setting_row(*label, *detail, toggle, palette).into_any_element())
            })
            .collect();
        scope_rows.push(Some(
            ui::setting_row(
                "Agents on other machines",
                "Work on your remote hosts and cloud machines.",
                self.switch(
                    "keep-awake-scope-remote",
                    options.remote,
                    inner,
                    |s, on| {
                        let mut options = s.keep_awake_options();
                        options.remote = on;
                        s.keep_awake_options = Some(options);
                    },
                    cx,
                ),
                palette,
            )
            .into_any_element(),
        ));
        let scope = ui::group(scope_rows, palette);
        // Remote control's rule holds whatever the switch above says: a turn from the phone is not cut by idle sleep.
        let remote_control = ui::group(
            [Some(
                ui::setting_row(
                    "Keep this computer awake while Remote control is on",
                    "So your phone always reaches it. On a laptop, only while it's plugged in. While Remote control is on, a running turn keeps it awake either way.",
                    self.switch(
                        "keep-awake-remote-control",
                        self.settings.keeps_awake_for_remote_control(),
                        locked,
                        |s, on| s.keep_awake_remote_control = Some(on),
                        cx,
                    ),
                    palette,
                )
                .into_any_element(),
            )],
            palette,
        );

        v_flex()
            .children(read_only_note(palette))
            .child(ui::group_head("General", palette).mt(px(0.)))
            .child(general)
            .child(ui::footnote("These apply to every activity in scope.", palette))
            .child(ui::group_head("Longest hold", palette))
            .child(limits)
            .child(ui::footnote(
                "Past a limit, that work stops holding the computer. It keeps running.",
                palette,
            ))
            .child(ui::group_head("Activity scope", palette))
            .child(self.field("keep-awake-scope", scope, cx))
            .child(ui::group_head("Remote control", palette))
            .child(remote_control)
            .child(ui::group_head("Now", palette))
            .child(self.now_card(palette, cx))
            .children(nexus_desktop_keep_awake::problem().map(|problem| ui::error_line(problem, palette)))
            .children(self.problem.clone().map(|problem| ui::error_line(problem, palette)))
    }
}
