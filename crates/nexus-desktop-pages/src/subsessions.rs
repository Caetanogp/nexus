//! Settings › Subsessions. Device settings and the current account's saved project choices.
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use nexus_desktop_core::settings::{OrchestrationLimits, Settings};
use nexus_workbench::WatchNoticeLimit;
use nexus_workbench::event::SessionAgent;
use nexus_workbench::harness::harness;
use nexus_workbench::session_choice::Preference;

use super::desktop_app::{read_only_note, save_settings};
use super::{Ctx, DeviceCtx, palette, ui};
use crate::desktop_settings::Changed;
use crate::palette::Palette;

mod default_computer;
mod limits;
mod watch_notice;
use limits::Limit;
use watch_notice::WatchNoticeInput;

#[cfg(test)]
#[path = "subsessions_tests.rs"]
mod tests;

pub(super) fn build(device: DeviceCtx, account: Option<Ctx>, window: &mut Window, cx: &mut App) -> Option<AnyView> {
    let view = cx.new(|cx| {
        let mut page = SubsessionsPage::new(window, cx);
        // Signed in: the computer that runs local subsessions, which Gateway keeps.
        page.default_computer = account.map(|account| cx.new(|cx| default_computer::DefaultComputer::new(account, cx)));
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

struct LimitInput {
    kind: Limit,
    number: Entity<InputState>,
    slider: Entity<SliderState>,
    problem: Option<String>,
}

struct SubsessionsPage {
    device: Option<DeviceCtx>,
    settings: Settings,
    limits: Vec<LimitInput>,
    watch_notice: WatchNoticeInput,
    saving: bool,
    problem: Option<String>,
    overrides: Option<Result<u32, String>>,
    checking_overrides: bool,
    service_restart_needed: bool,
    default_computer: Option<Entity<default_computer::DefaultComputer>>,
    _subscriptions: Vec<Subscription>,
}

impl SubsessionsPage {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::new();
        let limits = Limit::ALL.map(|kind| {
            let number = cx.new(|cx| InputState::new(window, cx).placeholder("No limit"));
            let slider = cx.new(|_| SliderState::new().min(0.).max(kind.slider_max()).step(1.));
            subscriptions.push(cx.subscribe_in(
                &number,
                window,
                move |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } | InputEvent::Blur => this.commit_limit(kind, window, cx),
                    InputEvent::Change => {
                        this.limits[kind as usize].problem = None;
                        cx.notify();
                    }
                    _ => {}
                },
            ));
            subscriptions.push(cx.subscribe_in(
                &slider,
                window,
                move |this: &mut Self, _, event: &SliderEvent, window, cx| match event {
                    SliderEvent::Change(value) | SliderEvent::Release(value) => {
                        if this.saving {
                            return;
                        }
                        let value = f64::from(value.start());
                        let row = &mut this.limits[kind as usize];
                        row.problem = None;
                        row.number
                            .update(cx, |state, cx| state.set_value(value.to_string(), window, cx));
                        if matches!(event, SliderEvent::Release(_)) {
                            this.commit_limit(kind, window, cx);
                        }
                        cx.notify();
                    }
                },
            ));
            LimitInput {
                kind,
                number,
                slider,
                problem: None,
            }
        });
        let (watch_notice, subscription) = WatchNoticeInput::new(window, cx);
        subscriptions.push(subscription);
        Self {
            device: None,
            settings: Settings::default(),
            limits: Vec::from(limits),
            watch_notice,
            saving: false,
            problem: None,
            overrides: None,
            checking_overrides: false,
            service_restart_needed: false,
            default_computer: None,
            _subscriptions: subscriptions,
        }
    }

    fn sync_inputs(&mut self, window: &mut Window, cx: &mut App) {
        self.watch_notice.sync(&self.settings, window, cx);
        let limits = self.settings.orchestration.as_ref();
        for row in &mut self.limits {
            if row.number.read(cx).focus_handle(cx).is_focused(window) {
                continue;
            }
            let value = limits.and_then(|limits| row.kind.get(limits));
            let text = value.map(|value| value.to_string()).unwrap_or_default();
            if row.number.read(cx).value().as_ref() != text {
                row.number.update(cx, |state, cx| state.set_value(text, window, cx));
            }
            row.slider.update(cx, |state, cx| {
                state.set_value(row.kind.slider_value(value), window, cx);
            });
            row.problem = None;
        }
    }

    fn visible(&self) -> (bool, bool) {
        let subsessions = self.settings.subsessions_on();
        let limits = subsessions
            && self
                .settings
                .orchestration
                .as_ref()
                .is_some_and(|limits| limits.limits_on);
        (subsessions, limits)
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
                Err(error) => eprintln!("nexus-desktop-gpui: could not refresh subsession limits: {error}"),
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

    /// Parse the field and move the thumb while keeping the exact typed value for storage.
    fn read_limit(&mut self, kind: Limit, window: &mut Window, cx: &mut Context<Self>) -> Result<Option<f64>, String> {
        let row = &mut self.limits[kind as usize];
        let result = kind.parse(row.number.read(cx).value().as_ref());
        row.problem = result.as_ref().err().cloned();
        if let Ok(value) = &result {
            row.slider
                .update(cx, |state, cx| state.set_value(kind.slider_value(*value), window, cx));
        }
        cx.notify();
        result
    }

    fn commit_limit(&mut self, kind: Limit, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked() || !self.visible().1 {
            return;
        }
        if let Ok(value) = self.read_limit(kind, window, cx)
            && self.settings.orchestration.as_ref().and_then(|limits| kind.get(limits)) != value
        {
            self.save(
                move |settings| kind.set(settings.orchestration.get_or_insert_with(Default::default), value),
                window.window_handle(),
                cx,
            );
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
        v_flex()
            .child(ui::group_head("When an agent hands off work", palette))
            .child(ui::group(
                [
                    Some(ui::setting_row("Default for projects", detail, control, palette).into_any_element()),
                    overrides,
                ],
                palette,
            ))
            .children(error)
            .into_any_element()
    }

    /// One limit: a slider for common values, and a field for any value.
    fn limit_row(&self, row: &LimitInput, limits: &OrchestrationLimits, palette: Palette) -> AnyElement {
        let locked = self.locked();
        let value = row.kind.get(limits);
        let control = h_flex()
            .gap(px(12.))
            .child(
                div()
                    .w(px(114.))
                    .when(value.is_none(), |slider| slider.opacity(0.45))
                    .child(Slider::new(&row.slider).horizontal().disabled(locked)),
            )
            .child(div().w(px(110.)).child(Input::new(&row.number).disabled(locked)));
        let detail = row.problem.clone().unwrap_or_else(|| {
            if value == Some(0.) {
                row.kind.zero_detail()
            } else {
                row.kind.detail()
            }
        });
        ui::setting_row(row.kind.label(), detail, control, palette).into_any_element()
    }

    /// The limits, grouped by what each one counts. Each group is a card under its own heading.
    fn limit_groups(&self, palette: Palette) -> AnyElement {
        let limits = self.settings.orchestration.clone().unwrap_or_default();
        v_flex()
            .children(Limit::GROUPS.map(|(head, kinds)| {
                v_flex().child(ui::group_head(head, palette)).child(ui::group(
                    kinds
                        .iter()
                        .map(|kind| Some(self.limit_row(&self.limits[*kind as usize], &limits, palette))),
                    palette,
                ))
            }))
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
        let (subsessions, limits) = self.visible();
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
        let limits_switch = self.on_off(
            "subsessions-limits",
            "Limits",
            "Cap what subsessions can start, run and spend.",
            limits,
            |settings, on| {
                settings
                    .orchestration
                    .get_or_insert_with(OrchestrationLimits::default)
                    .limits_on = on;
            },
            cx,
        );
        let dependent = v_flex()
            .child(ui::card_rule(palette))
            .child(other_agents)
            .child(ui::card_rule(palette))
            .child(other_projects)
            .child(ui::card_rule(palette))
            .child(limits_switch)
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
            .child(crate::motion::reveal(
                "subsessions-limit-groups",
                open && limits,
                Some(self.limit_groups(palette)),
            ))
            .child(self.watch_notice_row(palette, cx))
            .children(self.problem.clone().map(|problem| ui::error_line(problem, palette)))
    }
}
