//! The model panel's Who pays, for a new session on Gateway: one select row, the same for every agent. Closed, it
//! shows the pick and what it means. A click opens the choices under it, each with its full name, so a long plan or
//! organization name wraps instead of clipping. A choice that can't run stays in the list, locked, and a line under
//! the select says why.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::driver::label;
use nexus_workbench::event::{SessionAgent, Via};

use super::{LaunchRow, auto_row_hint, payer_name, plan_only, plan_payer_label};
use crate::code_run::Payer;
use crate::palette::Palette;
use crate::workspace::{Workspace, menu_item_hover};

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

/// What the plan means for an agent that signs in on each cloud machine (design page "Codex", board C2).
const CLOUD_PLAN_NOTE: &str = "Sign in once on each new cloud machine with a code";

/// Who pays for a cloud session with an agent that signs in on its machine (Codex): the person's plan and Team API,
/// the plan first when the person has one. None for every other agent, which keeps [`pay_options`].
pub(in crate::workspace) fn cloud_pay_options(agent: SessionAgent, has_plan: bool) -> Option<Vec<PayOption>> {
    if !nexus_workbench::cloud_agent::cloud_agent(agent).device_sign_in() {
        return None;
    }
    let plan = PayOption {
        pick: Some(Via::Subscription),
        name: format!("Your {}", plan_payer_label(agent)),
        locked: !has_plan,
    };
    let team = PayOption {
        pick: Some(Via::Nexus),
        name: "Team API".into(),
        locked: false,
    };
    Some(if has_plan { vec![plan, team] } else { vec![team, plan] })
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

/// The route Auto takes for `agent`, as [`super::CodeForm::row_pay`] resolves it with no pick.
fn auto_via(workspace: &Workspace, agent: SessionAgent) -> Option<Via> {
    let form = &workspace.code_form;
    if agent == SessionAgent::Acp {
        return None;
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

    /// Who pays for a cloud session with `agent` and no pick: an agent that signs in on its machine runs on the
    /// person's plan when they have one (C2), else on Team API. Any other agent, or a pick, as the form says.
    fn cloud_via_for(&self, agent: SessionAgent) -> Via {
        let form = &self.code_form;
        match form.via_for(agent) {
            None if cloud_pay_options(agent, true).is_some() => match self.has_plan_account(agent) {
                true => Via::Subscription,
                false => Via::Nexus,
            },
            _ => form.row_pay(agent, "").via,
        }
    }

    /// Who pays for the new cloud session this form starts ([`Self::cloud_via_for`] for its agent).
    pub(in crate::workspace) fn cloud_via(&self) -> Via {
        match cloud_pay_options(self.code_form.agent, true) {
            Some(_) if self.code_form.via_for(self.code_form.agent).is_none() => {
                self.cloud_via_for(self.code_form.agent)
            }
            _ => self.code_form.effective_via(),
        }
    }

    /// The Who pays section of the model panel for `row`, on Gateway.
    pub(super) fn render_who_pays(&self, row: &LaunchRow, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let form = &self.code_form;
        let agent = row.agent;
        if agent == SessionAgent::Acp {
            return div().into_any_element();
        }
        let org = self
            .org_scope
            .account(cx)
            .map(|account| account.org_name.clone())
            .unwrap_or_default();
        let plans = form.plans_allowed();
        let coding = agent.coding().is_some();
        let installed = coding && self.agent_installed(agent);
        let row_pay = form.row_pay(agent, &org);
        let cloud_options = self
            .cloud_ui
            .on
            .then(|| cloud_pay_options(agent, self.has_plan_account(agent)))
            .flatten();
        let cloud = cloud_options.is_some();
        let options = cloud_options.unwrap_or_else(|| pay_options(agent, &org, plans, installed));
        // On Cloud with no Auto row, no pick shows the route the session takes (`cloud_via`).
        let marked = match shown_pick(agent, row_pay.marked()) {
            None if cloud => Some(self.cloud_via_for(agent)),
            marked => marked,
        };
        let auto_hint = {
            let resolved = auto_via(self, agent)
                .and_then(|via| form.access.as_ref().map(|access| access.payer(agent, via, &org).0));
            auto_row_hint(resolved, plans, agent, &org)
        };
        let open = self.composer.state(cx).picker.who_pays_open.as_ref() == Some(row);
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

        let toggle = row.clone();
        let select = h_flex()
            .id("launch-who-pays")
            .gap(px(8.))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(8.))
            .bg(palette.hover)
            .cursor_pointer()
            .hover(|style| menu_item_hover(style, palette))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.composer.edit(cx, |composer, _| {
                    composer.picker.who_pays_open = if composer.picker.who_pays_open.as_ref() == Some(&toggle) {
                        None
                    } else {
                        Some(toggle.clone())
                    };
                });
                cx.notify();
            }))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(1.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(palette.foreground)
                            .child(name),
                    )
                    .children(note.map(|note| div().text_size(px(12.)).text_color(palette.faint).child(note))),
            )
            .child(
                Icon::new(if open { Lucide::ChevronUp } else { Lucide::ChevronDown })
                    .size(px(14.))
                    .text_color(palette.icon),
            );

        let menu = open.then(|| {
            let mut list = v_flex()
                .p(px(3.))
                .gap(px(1.))
                .rounded(px(8.))
                .border_1()
                .border_color(palette.border)
                .bg(palette.menu);
            for option in &options {
                list = list.child(self.pay_choice(row, option, option.pick == marked, palette, cx));
            }
            list.child(
                h_flex()
                    .id("launch-link-plan")
                    .gap(px(8.))
                    .min_h(px(28.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .cursor_pointer()
                    .hover(|style| menu_item_hover(style, palette).text_color(palette.foreground))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.composer
                            .edit(cx, |composer, _| composer.picker.who_pays_open = None);
                        this.close_launch_menu(cx);
                        this.open_native(crate::pages::PageId::Subscriptions, window, cx);
                    }))
                    .child(Icon::new(Lucide::Plus).size(px(12.)).text_color(palette.icon))
                    .child("Link a plan…"),
            )
        });

        // Why a choice is locked, or why nothing pays yet: always in a line, never in a tooltip only.
        let plan_reason = if !coding {
            None
        } else if !plans {
            Some(self.plan_off_reason(&plan_payer_label(agent), &org, palette))
        } else if !installed {
            Some(self.plan_install_reason(agent, palette, cx))
        } else {
            None
        };
        let budget_reason = plan_only(agent).then(|| {
            div()
                .text_size(px(12.))
                .text_color(palette.faint)
                .child(format!("{} runs on its own plan only", label(agent)))
        });
        let payer_reason = match row_pay.payer {
            // The key source stays, with its reason; who may add a key gets the way to it.
            Payer::None => Some(self.no_key_reason(agent, palette, cx).text_size(px(12.))),
            Payer::Checking => Some(
                div()
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .child("Checking who pays…"),
            ),
            Payer::Key | Payer::Credits | Payer::Plan => None,
        };

        v_flex()
            .id("launch-via")
            .gap(px(6.))
            .child(div().text_size(px(11.5)).text_color(palette.faint).child("Who pays"))
            .child(select)
            .children(menu)
            .children(plan_reason)
            .children(budget_reason)
            .children(payer_reason)
            .into_any_element()
    }

    /// One choice in the open Who pays menu: a radio, a lock when it can't run, and its full name.
    fn pay_choice(
        &self,
        row: &LaunchRow,
        option: &PayOption,
        on: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = match option.pick {
            None => "launch-via-auto",
            Some(Via::Subscription) => "launch-via-plan",
            Some(_) => "launch-via-nexus",
        };
        let (pick, row) = (option.pick, row.clone());
        let radio = div()
            .flex_none()
            .size(px(12.))
            .rounded_full()
            .border_color(if on { palette.foreground } else { palette.icon })
            .map(|dot| if on { dot.border(px(3.5)) } else { dot.border_1() });
        h_flex()
            .id(id)
            .gap(px(8.))
            .min_h(px(28.))
            .py(px(5.))
            .px(px(8.))
            .rounded(px(6.))
            .text_size(px(12.5))
            .text_color(if option.locked {
                palette.muted
            } else {
                palette.foreground
            })
            .when(on, |choice| choice.bg(palette.selected))
            .child(radio)
            .when(option.locked, |choice| {
                choice.child(Icon::new(Lucide::Lock).size(px(11.)).text_color(palette.icon))
            })
            .child(div().flex_1().min_w(px(0.)).truncate().child(option.name.clone()))
            .when(!option.locked, |choice| {
                choice
                    .cursor_pointer()
                    .when(!on, |choice| choice.hover(|style| menu_item_hover(style, palette)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.composer
                            .edit(cx, |composer, _| composer.picker.who_pays_open = None);
                        this.select_launch_row(row.clone());
                        match pick {
                            Some(Via::Subscription) => this.code_form.pick_plan(row.agent),
                            via => {
                                this.code_form.provider = None;
                                this.code_form.set_via(via);
                            }
                        }
                        this.refresh_auto_route(cx);
                        cx.notify();
                    }))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{PayOption, Payer, SessionAgent, Via, cloud_pay_options, pay_note, pay_options, plan_only, shown_pick};

    /// C2: Codex on Cloud offers the person's plan first when they have one, else Team API first. Other agents keep
    /// the usual list.
    #[test]
    fn codex_on_cloud_offers_the_plan_first_when_the_person_has_one() {
        let options = cloud_pay_options(SessionAgent::Codex, true).expect("Codex signs in on the machine");
        assert_eq!(picks(&options), [Some(Via::Subscription), Some(Via::Nexus)]);
        assert!(options[0].name.starts_with("Your ") && options[0].name.ends_with(" plan"));
        assert_eq!(options[1].name, "Team API");
        assert!(options.iter().all(|option| !option.locked));

        let options = cloud_pay_options(SessionAgent::Codex, false).expect("Codex signs in on the machine");
        assert_eq!(picks(&options), [Some(Via::Nexus), Some(Via::Subscription)]);
        assert!(options[1].locked);

        assert_eq!(cloud_pay_options(SessionAgent::Claude, true), None);
    }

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
