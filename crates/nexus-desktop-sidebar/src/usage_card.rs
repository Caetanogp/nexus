//! The usage card at the sidebar's foot shows one of two views: Nexus usage and budget, or the person's own agent
//! plans (Claude, Codex and the others they connected). Its chevron switches between them. The person's pick is kept
//! for this device (`sidebarUsageCard`, `paths::sidebar_usage_card`). Until they pick, [`default_view`] decides. The
//! app's `workspace/sidebar_budget.rs` draws the card.

use nexus_workbench::event::SessionAgent;
use nexus_workbench::plans::PlanUsage;

/// How many of the newest sessions the default reads.
pub const RECENT: usize = 10;

/// What the card shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardView {
    /// The person's Nexus budget and usage.
    Nexus,
    /// The usage limits of the person's own agent plans.
    Plans,
}

impl CardView {
    fn key(self) -> &'static str {
        match self {
            CardView::Nexus => "nexus",
            CardView::Plans => "plans",
        }
    }

    fn parse(key: &str) -> Option<CardView> {
        [CardView::Nexus, CardView::Plans]
            .into_iter()
            .find(|view| view.key() == key)
    }

    /// The other view: what the chevron switches to.
    pub fn other(self) -> CardView {
        match self {
            CardView::Nexus => CardView::Plans,
            CardView::Plans => CardView::Nexus,
        }
    }
}

/// The view the card shows before the person picks one. It shows the plans when most of the newest sessions run on a
/// connected plan of their agent. `plans` is None until this computer's plans are read: then a session that its plan
/// pays for counts. `recent` lists the newest sessions first: each one's agent, and whether the person's own plan pays
/// for it.
pub fn default_view(plans: Option<&[PlanUsage]>, recent: impl IntoIterator<Item = (SessionAgent, bool)>) -> CardView {
    let connected =
        |agent: SessionAgent| plans.is_none_or(|plans| plans.iter().any(|plan| plan.agent == agent && plan.signed_in));
    let (mut total, mut on_plan) = (0, 0);
    for (agent, plan_billed) in recent.into_iter().take(RECENT) {
        total += 1;
        if plan_billed && connected(agent) {
            on_plan += 1;
        }
    }
    if total > 0 && on_plan * 2 > total {
        CardView::Plans
    } else {
        CardView::Nexus
    }
}

/// The person's pick, and how often they switched while the app ran.
#[derive(Debug, Default)]
pub struct UsageCard {
    picked: Option<CardView>,
    switches: usize,
}

impl UsageCard {
    /// The pick kept on this device; none when the person never picked.
    pub fn load() -> UsageCard {
        UsageCard {
            picked: nexus_desktop_services::paths::sidebar_usage_card().and_then(|key| CardView::parse(&key)),
            switches: 0,
        }
    }

    /// The view to show: the person's pick, else the default.
    pub fn shown(&self, default: impl FnOnce() -> CardView) -> CardView {
        self.picked.unwrap_or_else(default)
    }

    /// The chevron was pressed while the card showed `shown`: show the other view, and keep it for the next start.
    pub fn switch(&mut self, shown: CardView) -> CardView {
        let next = shown.other();
        self.picked = Some(next);
        self.switches += 1;
        nexus_desktop_services::paths::save_sidebar_usage_card(next.key());
        next
    }

    /// How often the person switched since the app started: the switch's animation id, so each switch plays once
    /// and a launch plays none.
    pub fn switches(&self) -> usize {
        self.switches
    }
}

#[cfg(test)]
#[path = "usage_card_tests.rs"]
mod tests;
