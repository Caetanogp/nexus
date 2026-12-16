//! Settings › Subsessions. Device settings and the current account's saved project choices.
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

use nexus_desktop_core::settings::Settings;
use nexus_workbench::WatchNoticeLimit;
use nexus_workbench::event::SessionAgent;
use nexus_workbench::harness::harness;
use nexus_workbench::session_choice::Preference;

use super::desktop_app::{read_only_note, save_settings};
use super::{Ctx, DeviceCtx, palette, ui};
use crate::desktop_settings::Changed;
use crate::palette::Palette;

mod default_computer;
mod runs_on;
mod watch_notice;
use watch_notice::WatchNoticeInput;

#[cfg(test)]
#[path = "subsessions_tests.rs"]
mod tests;

pub(super) fn build(device: DeviceCtx, account: Option<Ctx>, window: &mut Window, cx: &mut App) -> Option<AnyView> {
    let view = cx.new(|cx| {
        let mut page = SubsessionsPage::new(window, cx);
        // Signed in: the computer that runs local subsessions, which Gateway keeps.
        page.default_computer = account.map(|account| cx.new(|cx| default_computer::DefaultComputer::new(account, cx)));
        page.read_cloud(cx);
        page._subscriptions
            .push(cx.observe_global_in::<Changed>(window, |this, window, cx| {
                if this.device.is_some() && !this.saving {
                    this.settings = cx.global::<Changed>().settings.clone();
                    this.sync_inputs(window, cx);
                    cx.notify();
                }
            }));
        let read_revision = Changed::revision(cx);
        cx.spawn_in(window, async move |this, cx| {
            let settings = cx
                .background_executor()
                .spawn(async { crate::desktop_settings::load() })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.settings = cx
                    .try_global::<Changed>()
                    .filter(|changed| changed.revision > read_revision)
                    .map(|changed| changed.settings.clone())
                    .unwrap_or(settings);
                this.sync_inputs(window, cx);
                this.refresh_overrides(&device, false, cx);
                this.device = Some(device);
                cx.notify();
            })
            .ok();
        })
        .detach();
        page
    });
    Some(view.into())
}

struct SubsessionsPage {
    device: Option<DeviceCtx>,
    settings: Settings,
    watch_notice: WatchNoticeInput,
    saving: bool,
    problem: Option<String>,
    overrides: Option<Result<u32, String>>,
    checking_overrides: bool,
    service_restart_needed: bool,
    default_computer: Option<Entity<default_computer::DefaultComputer>>,
    /// Why cloud machines can't start for the person, as Gateway said: "Where new sessions run" greys Cloud.
    cloud_closed: Option<&'static str>,
    _subscriptions: Vec<Subscription>,
}

impl SubsessionsPage {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::new();
        let (watch_notice, subscription) = WatchNoticeInput::new(window, cx);
        subscriptions.push(subscription);
        Self {
            device: None,
            settings: Settings::default(),
            watch_notice,
            saving: false,
            problem: None,
            overrides: None,
            checking_overrides: false,
            service_restart_needed: false,
            default_computer: None,
            cloud_closed: None,
            _subscriptions: subscriptions,
        }
    }

    fn sync_inputs(&mut self, window: &mut Window, cx: &mut App) {
        self.watch_notice.sync(&self.settings, window, cx);
    }

    /// Whether agents may start subsessions: the rows that depend on it show only then.
    fn visible(&self) -> bool {
        self.settings.subsessions_on()
    }

    fn locked(&self) -> bool {
        self.device.is_none() || self.saving || !crate::desktop_settings::writable()
    }

    fn save(
        &mut self,
        change: impl FnOnce(&mut Settings) + Send + 'static,
        window: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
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
            move |this, result, cx| match window.update(cx, |_, window, cx| {
                this.finish_save(result.map(|(settings, ())| settings), window, cx)
            }) {
                Ok(Some(limit)) => this.save_watch_notice_limit(limit, window, cx),
                Ok(None) => cx.notify(),
                Err(error) => eprintln!("nexus-desktop-gpui: could not refresh subsession settings: {error}"),
            },
        );
        cx.notify();
    }

    fn finish_save(
        &mut self,
        result: Result<Settings, String>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<WatchNoticeLimit> {
        self.saving = false;
        match result {
            Ok(settings) => self.settings = settings,
            Err(error) => self.problem = Some(error),
        }
        self.sync_inputs(window, cx);
        if std::mem::take(&mut self.watch_notice.queued) {
            self.watch_notice.choose(&self.settings, window, cx)
        } else {
            None
        }
    }

    fn refresh_overrides(&mut self, device: &DeviceCtx, clear: bool, cx: &mut Context<Self>) {
        let access = (device.code)(cx);
        if !clear {
            self.service_restart_needed = matches!(
                access.service,
                Some(nexus_remote::machine::Status::Connected { host, .. })
                    if !host.features.iter().any(|feature| feature == nexus_workbench::orchestra::LIMITS_FEATURE)
            );
        }
        let Some(projects) = access.projects else { return };
        self.checking_overrides = true;
        let answer = projects.session_start_overrides(clear);
        cx.spawn(async move |this, cx| {
            let result = answer
                .await
                .unwrap_or_else(|_| Err("Code stopped before it answered.".into()));
            this.update(cx, |this, cx| {
                this.checking_overrides = false;
                this.overrides = Some(result.map_err(|error| {
                    if error.contains("Unknown command wb_session_start_overrides") {
                        this.service_restart_needed = true;
                        "Restart the Nexus background service to count project choices.".into()
                    } else {
                        error
                    }
                }));
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// The hand-off default: one choice of three, as a segmented control, and the projects that keep their own.
    fn hand_off(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let choices = [
            (Preference::Ask, "Ask first"),
            (Preference::New, "New session"),
            (Preference::Here, "Same session"),
        ];
        let picked = self.settings.subsessions().first_start;
        let locked = self.locked();
        let control = ui::tabs(palette).children(choices.map(|(preference, label)| {
            ui::tab(
                SharedString::from(format!("subsessions-first-{preference:?}")),
                label,
                picked == preference,
                palette,
            )
            .when(!locked && picked != preference, |tab| {
                tab.on_click(cx.listener(move |this, _, window, cx| {
                    this.save(
                        move |settings| settings.subsessions_first_start = Some(preference),
                        window.window_handle(),
                        cx,
                    );
                }))
            })
        }));
        let detail = if self.service_restart_needed {
            "Restart the Nexus background service to apply this choice."
        } else {
            "A project's saved choice applies to all starts into that project, including requests from agents in other projects."
        };
        let count = self
            .overrides
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .copied()
            .filter(|count| *count > 0);
        let overrides = count.map(|count| {
            let text = match count {
                1 => "1 project uses its own choice.".to_string(),
                count => format!("{count} projects use their own choice."),
            };
            ui::card_row()
                .child(ui::note(text, palette).flex_1())
                .child(
                    ui::button("subsessions-clear-overrides", "Use this for all projects", palette).when(
                        !locked && !self.checking_overrides,
                        |button| {
                            button.on_click(cx.listener(|this, _, _, cx| {
                                if let Some(device) = this.device.clone() {
                                    this.refresh_overrides(&device, true, cx);
                                }
                            }))
                        },
                    ),
                )
                .into_any_element()
        });
        let error = self
            .overrides
            .as_ref()
            .and_then(|result| result.as_ref().err())
            .map(|error| ui::error_line(error.clone(), palette));
        let [runs_on, cloud_reason] = self.runs_on_rows(palette, cx);
        v_flex()
            .child(ui::group_head("When an agent hands off work", palette))
            .child(ui::group(
                [
                    Some(ui::setting_row("Default for projects", detail, control, palette).into_any_element()),
                    runs_on,
                    cloud_reason,
                    overrides,
                ],
                palette,
            ))
            .children(error)
            .into_any_element()
    }

    fn on_off(
        &self,
        id: &'static str,
        label: &'static str,
        detail: &'static str,
        on: bool,
        apply: impl FnOnce(&mut Settings, bool) + Copy + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = palette(cx);
        let locked = self.locked();
        let toggle = ui::switch(id, on, locked, palette).when(!locked, |toggle| {
            toggle.on_click(cx.listener(move |this, _, window, cx| {
                this.save(move |settings| apply(settings, !on), window.window_handle(), cx)
            }))
        });
        ui::setting_row(label, detail, toggle, palette)
    }

    /// One switch per agent: whether agents may start, schedule or hand off to sessions of it.
    fn agent_switches(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let agents = self.settings.subsessions().agents;
        let locked = self.locked();
        let rows = SessionAgent::ALL.map(|agent| {
            let on = agents.allows(agent);
            let label = harness(agent).label();
            let toggle = ui::switch(
                SharedString::from(format!("subsessions-agent-{}", agent.as_str())),
                on,
                locked,
                palette,
            )
            .when(!locked, |toggle| {
                toggle.on_click(cx.listener(move |this, _, window, cx| {
                    this.save(
                        move |settings| settings.set_subsession_agent(agent, !on),
                        window.window_handle(),
                        cx,
                    )
                }))
            });
            let detail = format!("Let agents start {label} sessions.");
            Some(ui::setting_row(label, detail, toggle, palette).into_any_element())
        });
        v_flex()
            .child(ui::group_head(
                "Agents for subsessions, schedules and handoffs",
                palette,
            ))
            .child(ui::group(rows, palette))
            .into_any_element()
    }
}

impl Render for SubsessionsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(cx);
        let subsessions = self.visible();
        // The rows that depend on a switch open and close with `motion::reveal`, so the page never jumps.
        let open = subsessions && self.device.is_some();
        let main_switch = self.on_off(
            "subsessions-switch",
            "Let agents start subsessions",
            "Agents in sessions you start can start sessions of their own.",
            subsessions,
            |settings, on| settings.subsessions = Some(on),
            cx,
        );
        // The card's first row, and its only one while the rows under it are folded.
        let main_switch = match &self.device {
            Some(device) => {
                device
                    .settings_fields
                    .card_field("subsessions", main_switch, None, ui::CardEdge::ONLY.above(open), cx)
            }
            None => main_switch,
        };
        let other_agents = self.on_off(
            "subsessions-cross-agent",
            "Use other agents",
            "Claude Code can start a Codex subsession, and the reverse.",
            self.settings.cross_agent_subsessions_on(),
            Settings::set_cross_agent_subsessions,
            cx,
        );
        let other_projects = self.on_off(
            "subsessions-cross-project",
            "Use other projects",
            "A subsession can run in another open, trusted project.",
            self.settings.cross_project_subsessions_on(),
            Settings::set_cross_project_subsessions,
            cx,
        );
        let dependent = v_flex()
            .child(ui::card_rule(palette))
            .child(other_agents)
            .child(ui::card_rule(palette))
            .child(other_projects)
            .into_any_element();
        v_flex()
            .children(read_only_note(palette))
            .child(ui::card_frame(palette).child(main_switch).child(crate::motion::reveal(
                "subsessions-dependent",
                open,
                Some(dependent),
            )))
            .child(crate::motion::reveal(
                "subsessions-agents",
                open,
                Some(self.agent_switches(palette, cx)),
            ))
            .child(crate::motion::reveal(
                "subsessions-hand-off",
                open,
                Some(self.hand_off(palette, cx)),
            ))
            .child(crate::motion::reveal(
                "subsessions-default-computer",
                open && self.default_computer.is_some(),
                self.default_computer.clone().map(|view| view.into_any_element()),
            ))
            .child(self.watch_notice_row(palette, cx))
            .children(self.problem.clone().map(|problem| ui::error_line(problem, palette)))
    }
}
