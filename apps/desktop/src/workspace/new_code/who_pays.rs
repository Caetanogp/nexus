//! Who pays for a new session, at the top of the gauge's popover (`gauge.rs`), for the composer's agent: one select,
//! the same for every agent. Closed, it shows the pick and what it means; open, the choices under it, each with its
//! full name. A choice that can't run stays in the list, locked, and a line under the select says why (rule M6). An
//! agent that can only ever use one payer shows it as a fact with its reason (rule M9). A model that needs a payer
//! locks the other choices (rule M3). The pick is saved for the agent (`CodeForm::via_for`, rule M4).

use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::gauge_popover::{PayAdd, PayChoice, WhoPays, click};
use nexus_workbench::driver::label;
use nexus_workbench::event::{SessionAgent, Via};

use super::{LaunchRow, auto_row_hint, payer_name, plan_only, plan_payer_label};
use crate::agents::modes::local_plan_agent;
use crate::code_run::Payer;
use crate::palette::Palette;
use crate::workspace::Workspace;
use crate::workspace::gauge_look::{OnlyPayer, forced_reason, only_payer};

/// One choice of the Who pays select.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::workspace) struct PayOption {
    /// `None` is Auto.
    pub pick: Option<Via>,
    pub name: String,
    /// It can't run here: the line under the select says why.
    pub locked: bool,
}

/// The choices, in the same order for every agent: Auto, the agent's plan (a coding agent has one), and the
/// organization's budget. Plans off or the agent missing locks the plan; an agent with no Gateway route locks the
/// budget.
pub(in crate::workspace) fn pay_options(
    agent: SessionAgent,
    org: &str,
    plans: bool,
    installed: bool,
) -> Vec<PayOption> {
    if agent == SessionAgent::Acp {
        return Vec::new();
    }
    let mut options = vec![PayOption {
        pick: None,
        name: "Auto".into(),
        locked: false,
    }];
    if agent.coding().is_some() {
        options.push(PayOption {
            pick: Some(Via::Subscription),
            name: plan_payer_label(agent),
            locked: !(plans && installed),
        });
    }
    options.push(PayOption {
        pick: Some(Via::Nexus),
        // Named as the budget it counts toward (`payer_name`), never "key" or "credits".
        name: payer_name(Payer::Credits, agent, org).unwrap_or_default(),
        locked: plan_only(agent),
    });
    options
}

/// The choices while the picked model needs `forced`: the others stay listed, locked (rules M3 and M6).
pub(in crate::workspace) fn lock_to(options: &mut [PayOption], forced: Via) {
    for option in options.iter_mut().filter(|option| option.pick != Some(forced)) {
        option.locked = true;
    }
}

/// What the plan means for an agent that signs in on each cloud machine (design page "Codex", board C2).
const CLOUD_PLAN_NOTE: &str = "Sign in once on each new cloud machine with a code";

/// Whether `agent` signs in on each cloud machine (Codex): its plan on Cloud needs its login on this computer.
fn signs_in_on_machine(agent: SessionAgent) -> bool {
    nexus_workbench::cloud_agent::cloud_agent(agent).device_sign_in()
}

/// What the pick means, under its name in the closed row. `None` when a reason line under the select says it instead.
pub(in crate::workspace) fn pay_note(
    pick: Option<Via>,
    agent: SessionAgent,
    payer: Payer,
    auto_hint: &str,
    org: &str,
) -> Option<String> {
    match pick {
        None => Some(auto_hint.to_string()),
        Some(Via::Subscription) => Some(format!("Runs with {}", label(agent))),
        Some(_) => matches!(payer, Payer::Key | Payer::Credits).then(|| {
            format!(
                "Counts toward {}'s budget",
                if org.is_empty() { "your organization" } else { org }
            )
        }),
    }
}

/// The pick the select shows. An agent with no Gateway route runs on its plan whatever was saved, so a saved budget
/// pick shows as the plan, never as the locked budget.
pub(in crate::workspace) fn shown_pick(agent: SessionAgent, marked: Option<Via>) -> Option<Via> {
    match marked {
        Some(Via::Nexus) if plan_only(agent) => Some(Via::Subscription),
        marked => marked,
    }
}

/// The route Auto takes for `agent`, as [`super::CodeForm::row_pay`] resolves it with no pick. On Cloud, an agent that
/// signs in on its machine runs on the person's plan when they have one (C2), else on the budget.
fn auto_via(workspace: &Workspace, agent: SessionAgent) -> Option<Via> {
    let form = &workspace.code_form;
    if agent == SessionAgent::Acp {
        return None;
    }
    if workspace.cloud_ui.on && signs_in_on_machine(agent) {
        return Some(match workspace.has_plan_account(agent) {
            true => Via::Subscription,
            false => Via::Nexus,
        });
    }
    let access = form.access.as_ref()?;
    Some(if plan_only(agent) {
        Via::Subscription
    } else if agent == SessionAgent::Nexus || !form.plans_allowed() {
        Via::Nexus
    } else {
        access.default_via(agent)
    })
}

fn line(text: impl Into<SharedString>, palette: Palette) -> AnyElement {
    div()
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(palette.faint)
        .child(text.into())
        .into_any_element()
}

impl Workspace {
    /// Whether the person has `agent`'s plan here: plans are allowed, and this computer is signed in to it.
    fn has_plan_account(&self, agent: SessionAgent) -> bool {
        let signed_in = self
            .plan_probe
            .local_reading()
            .and_then(|reading| reading.as_ref().ok())
            .is_some_and(|plans| plans.iter().any(|plan| plan.agent == agent && plan.signed_in));
        self.code_form.plans_allowed() && signed_in
    }

    /// Who pays for the new cloud session this form starts: Auto's route ([`auto_via`]) for an agent that signs in on
    /// its machine with no pick, else as the form says.
    pub(in crate::workspace) fn cloud_via(&self) -> Via {
        let agent = self.code_form.agent;
        match self.code_form.via_for(agent) {
            None if signs_in_on_machine(agent) => auto_via(self, agent).unwrap_or(Via::Nexus),
            _ => self.code_form.effective_via(),
        }
    }

    /// The payer a panel row needs, if any: one of OpenCode's Gateway rows runs on the budget, one of its own
    /// providers on its plan (`opencode_rows::pick_via`). Picking it moves who pays there (rule M3).
    pub(in crate::workspace) fn row_forced_via(&self, row: &LaunchRow) -> Option<Via> {
        crate::workspace::opencode_rows::pick_via(row.agent, self.opencode_sets(), self.launch_row_source(row))
    }

    /// The payer the composer's model needs, if any.
    fn form_forced_via(&self) -> Option<Via> {
        let form = &self.code_form;
        if form.auto_any || self.is_local() {
            return None;
        }
        self.row_forced_via(&LaunchRow {
            agent: form.agent,
            model: form.model.clone(),
        })
    }

    /// The name of payer `via` for the composer's agent: its plan, or the organization's budget.
    pub(in crate::workspace) fn via_name(&self, via: Via, cx: &App) -> String {
        let agent = self.code_form.agent;
        match via {
            Via::Subscription => plan_payer_label(agent),
            _ => payer_name(Payer::Credits, agent, &self.org_label(cx)).unwrap_or_default(),
        }
    }

    /// The model panel's line for a row that needs payer `via`.
    pub(in crate::workspace) fn forced_line(&self, row: &LaunchRow, via: Via, cx: &App) -> String {
        forced_reason(&self.via_name(via, cx), &self.row_name(row))
    }

    /// Who pays in the gauge's popover, for the composer's agent.
    pub(in crate::workspace) fn gauge_who_pays(&self, palette: Palette, cx: &mut Context<Self>) -> WhoPays {
        let form = &self.code_form;
        let agent = form.agent;
        let org = self.org_label(cx);
        if form.auto_any {
            let resolved = auto_via(self, agent)
                .and_then(|via| form.access.as_ref().map(|access| access.payer(agent, via, &org).0));
            return WhoPays::Fact {
                name: "Auto".into(),
                note: Some(auto_row_hint(resolved, form.plans_allowed(), agent, &org).into()),
                reasons: vec![line(
                    "Auto · any agent picks who pays. Pick a model to choose.",
                    palette,
                )],
            };
        }
        if self.is_local() {
            return self.local_who_pays(palette, cx);
        }
        match only_payer(agent) {
            Some(OnlyPayer::Profile) => WhoPays::Fact {
                name: "The profile's own sign-in pays".into(),
                note: None,
                reasons: Vec::new(),
            },
            Some(OnlyPayer::Budget) => WhoPays::Fact {
                name: payer_name(Payer::Credits, agent, &org).unwrap_or_default().into(),
                note: None,
                reasons: vec![line(
                    format!("{} runs through Gateway, on {}.", label(agent), budget_of(&org)),
                    palette,
                )],
            },
            Some(OnlyPayer::Plan) => {
                let plan = plan_payer_label(agent);
                let mut reasons = vec![line(
                    format!(
                        "{} runs on your {plan} only. It has no route through {}.",
                        label(agent),
                        budget_of(&org)
                    ),
                    palette,
                )];
                reasons.extend(self.plan_reasons(agent, &org, palette, cx));
                WhoPays::Fact {
                    name: plan.into(),
                    note: None,
                    reasons,
                }
            }
            None => self.select_who_pays(palette, cx),
        }
    }

    /// Why the agent's plan can't run now, when it can't: plans off, not signed in on Cloud, or not installed.
    fn plan_reasons(
        &self,
        agent: SessionAgent,
        org: &str,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let cloud = self.cloud_ui.on && signs_in_on_machine(agent);
        if agent.coding().is_none() {
            None
        } else if !self.code_form.plans_allowed() {
            Some(self.plan_off_reason(&plan_payer_label(agent), org, palette))
        } else if cloud && !self.has_plan_account(agent) {
            Some(line(
                format!("Sign in to your {} on this computer first", plan_payer_label(agent)),
                palette,
            ))
        } else if !cloud && !self.agent_installed(agent) {
            Some(self.plan_install_reason(agent, palette, cx))
        } else {
            None
        }
    }

    /// The select: Auto, the plan and the budget.
    fn select_who_pays(&self, palette: Palette, cx: &mut Context<Self>) -> WhoPays {
        let form = &self.code_form;
        let agent = form.agent;
        let org = self.org_label(cx);
        let plans = form.plans_allowed();
        // On Cloud, an agent that signs in on its machine needs its login here, not its install.
        let cloud = self.cloud_ui.on && signs_in_on_machine(agent);
        let installed = match cloud {
            true => self.has_plan_account(agent),
            false => agent.coding().is_some() && self.agent_installed(agent),
        };
        let row_pay = form.row_pay(agent, &org);
        let mut options = pay_options(agent, &org, plans, installed);
        let forced = self.form_forced_via();
        if let Some(forced) = forced {
            lock_to(&mut options, forced);
        }
        let marked = forced.or(shown_pick(agent, row_pay.marked()));
        let auto_hint = {
            let resolved = auto_via(self, agent)
                .and_then(|via| form.access.as_ref().map(|access| access.payer(agent, via, &org).0));
            auto_row_hint(resolved, plans, agent, &org)
        };
        let name = options
            .iter()
            .find(|option| option.pick == marked)
            .or(options.first())
            .map(|option| option.name.clone())
            .unwrap_or_default();
        let note = match marked {
            Some(Via::Subscription) if cloud => Some(CLOUD_PLAN_NOTE.to_string()),
            _ => pay_note(marked, agent, row_pay.payer, &auto_hint, &org),
        };

        let mut reasons = Vec::new();
        if let Some(forced) = forced {
            reasons.push(line(
                forced_reason(&self.via_name(forced, cx), &self.launch_chip_model()),
                palette,
            ));
        } else {
            reasons.extend(self.plan_reasons(agent, &org, palette, cx));
            if plan_only(agent) {
                reasons.push(line(format!("{} runs on its own plan only", label(agent)), palette));
            }
        }
        match row_pay.payer {
            // The key source stays, with its reason; who may add a key gets the way to it.
            Payer::None => reasons.push(
                self.no_key_reason(agent, palette, cx)
                    .text_size(px(12.))
                    .into_any_element(),
            ),
            Payer::Checking => reasons.push(line("Checking who pays…", palette)),
            Payer::Key | Payer::Credits | Payer::Plan => {}
        }

        let choices = options
            .iter()
            .map(|option| {
                let pick = option.pick;
                PayChoice {
                    id: match pick {
                        None => "gauge-via-auto",
                        Some(Via::Subscription) => "gauge-via-plan",
                        Some(_) => "gauge-via-nexus",
                    }
                    .into(),
                    name: option.name.clone().into(),
                    on: option.pick == marked,
                    locked: option.locked,
                    click: Some(click(cx.listener(move |this, _, _, cx| this.pick_payer(pick, cx)))),
                }
            })
            .collect();
        WhoPays::Select {
            name: name.into(),
            note: note.map(SharedString::from),
            open: self.plan_probe.gauge.select_open,
            options: choices,
            add: Some(PayAdd {
                label: "Link a plan…".into(),
                click: click(cx.listener(|this, _, window, cx| {
                    this.close_gauge(cx);
                    this.open_native(crate::pages::PageId::Subscriptions, window, cx);
                })),
            }),
            toggle: click(cx.listener(|this, _, _, cx| {
                this.plan_probe.gauge.select_open = !this.plan_probe.gauge.select_open;
                cx.notify();
            })),
            reasons,
        }
    }

    /// This computer: the agent's plan and each provider that only brings a key (design board S1). A server with its
    /// own models changes what runs, so it is picked in the model panel; while one runs, it pays.
    fn local_who_pays(&self, palette: Palette, cx: &mut Context<Self>) -> WhoPays {
        let form = &self.code_form;
        let agent = form.agent;
        let selected = form.selected_provider();
        if let Some(server) = selected.filter(|provider| provider.server_models.is_some()) {
            return WhoPays::Fact {
                name: server.name.clone().into(),
                note: Some("This server runs the model and pays for it".into()),
                reasons: Vec::new(),
            };
        }
        let plan = local_plan_agent(agent).then(|| PayChoice {
            id: "gauge-via-plan".into(),
            name: plan_payer_label(agent).into(),
            on: selected.is_none(),
            locked: false,
            click: Some(click(cx.listener(move |this, _, _, cx| {
                this.clear_failed_provider_draft();
                this.code_form.pick_plan(agent);
                this.plan_probe.gauge.select_open = false;
                cx.notify();
            }))),
        });
        let keys = form
            .providers
            .iter()
            .filter(|provider| provider.agents.contains(&agent) && provider.server_models.is_none())
            .enumerate()
            .map(|(ix, provider)| {
                let id = provider.id.clone();
                PayChoice {
                    id: format!("gauge-via-key-{ix}").into(),
                    name: provider.name.clone().into(),
                    on: selected.is_some_and(|on| on.id == provider.id),
                    locked: false,
                    click: Some(click(cx.listener(move |this, _, _, cx| {
                        this.clear_failed_provider_draft();
                        this.code_form.pick_local_provider(id.clone());
                        this.plan_probe.gauge.select_open = false;
                        cx.notify();
                    }))),
                }
            });
        let options: Vec<PayChoice> = plan.into_iter().chain(keys).collect();
        let name = options
            .iter()
            .find(|option| option.on)
            .map(|option| option.name.clone())
            .unwrap_or_else(|| "Choose a provider".into());
        let reasons = (form.needs_local_provider() || form.provider_selection_error().is_some())
            .then(|| line(format!("Pick a provider for {} to run on.", label(agent)), palette))
            .into_iter()
            .collect();
        WhoPays::Select {
            name,
            note: Some(format!("Runs with {}", label(agent)).into()),
            open: self.plan_probe.gauge.select_open,
            options,
            add: Some(PayAdd {
                label: "Add a provider…".into(),
                click: click(cx.listener(|this, _, window, cx| {
                    this.close_gauge(cx);
                    this.open_settings(crate::workspace::SettingsSection::LocalProviders, window, cx);
                })),
            }),
            toggle: click(cx.listener(|this, _, _, cx| {
                this.plan_probe.gauge.select_open = !this.plan_probe.gauge.select_open;
                cx.notify();
            })),
            reasons,
        }
    }

    /// A Who pays pick for the composer's agent, saved for that agent.
    fn pick_payer(&mut self, pick: Option<Via>, cx: &mut Context<Self>) {
        self.plan_probe.gauge.select_open = false;
        match pick {
            Some(Via::Subscription) => self.code_form.pick_plan(self.code_form.agent),
            via => {
                self.code_form.provider = None;
                self.code_form.set_via(via);
            }
        }
        self.refresh_auto_route(cx);
        self.probe_plans_in_view(cx);
        cx.notify();
    }
}

/// "Acme's budget", or the organization's when its name is not known.
fn budget_of(org: &str) -> String {
    if org.is_empty() {
        "your organization's budget".into()
    } else {
        format!("{org}'s budget")
    }
}

#[cfg(test)]
mod tests {
    use super::{PayOption, Payer, SessionAgent, Via, lock_to, pay_note, pay_options, plan_only, shown_pick};

    fn picks(options: &[PayOption]) -> Vec<Option<Via>> {
        options.iter().map(|option| option.pick).collect()
    }

    #[test]
    fn every_coding_agent_gets_auto_its_plan_and_the_budget() {
        for agent in [SessionAgent::Claude, SessionAgent::Codex, SessionAgent::Opencode] {
            let options = pay_options(agent, "Acme", true, true);
            assert_eq!(
                picks(&options),
                [None, Some(Via::Subscription), Some(Via::Nexus)],
                "{agent:?}"
            );
            assert_eq!(options[2].name, "Acme budget");
        }
    }

    #[test]
    fn plans_off_or_a_missing_agent_locks_the_plan_but_keeps_it_listed() {
        for (plans, installed) in [(false, true), (true, false)] {
            let options = pay_options(SessionAgent::Claude, "Acme", plans, installed);
            assert_eq!(options.len(), 3);
            assert!(options[1].locked);
            assert!(!options[0].locked && !options[2].locked);
        }
    }

    #[test]
    fn an_agent_with_no_gateway_route_lists_the_budget_locked_and_shows_its_plan() {
        let agent = SessionAgent::Antigravity;
        assert!(plan_only(agent));
        let options = pay_options(agent, "Acme", true, true);
        assert_eq!(picks(&options), [None, Some(Via::Subscription), Some(Via::Nexus)]);
        assert!(options[2].locked && !options[1].locked);
        // A budget pick saved earlier shows as the plan, which is what runs.
        assert_eq!(shown_pick(agent, Some(Via::Nexus)), Some(Via::Subscription));
        assert_eq!(shown_pick(SessionAgent::Claude, Some(Via::Nexus)), Some(Via::Nexus));
    }

    #[test]
    fn a_model_that_needs_the_budget_locks_the_other_choices_but_keeps_them_listed() {
        let mut options = pay_options(SessionAgent::Opencode, "Acme", true, true);
        lock_to(&mut options, Via::Nexus);
        let locked: Vec<bool> = options.iter().map(|option| option.locked).collect();
        assert_eq!(locked, [true, true, false]);
        assert_eq!(picks(&options).len(), 3);
    }

    #[test]
    fn a_long_organization_name_is_kept_whole() {
        let org = "Northwind Robotics Platform Engineering";
        let options = pay_options(SessionAgent::Claude, org, true, true);
        assert_eq!(options[2].name, format!("{org} budget"));
    }

    #[test]
    fn the_note_says_what_the_pick_means() {
        let agent = SessionAgent::Claude;
        assert_eq!(
            pay_note(None, agent, Payer::Credits, "Uses Acme budget now", "Acme").as_deref(),
            Some("Uses Acme budget now")
        );
        assert_eq!(
            pay_note(Some(Via::Nexus), agent, Payer::Credits, "", "Acme").as_deref(),
            Some("Counts toward Acme's budget")
        );
        // With no key, the reason line under the select speaks instead.
        assert_eq!(pay_note(Some(Via::Nexus), agent, Payer::None, "", "Acme"), None);
    }
}
