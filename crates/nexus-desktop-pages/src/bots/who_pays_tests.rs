use nexus_client::bots::{Bot, BotOwnerKind, BotPays, BotRunsOn};
use nexus_cloud::desktop::BotAccounts;

use super::*;

fn claude_bot(pays: BotPays) -> Bot {
    Bot {
        owner_kind: BotOwnerKind::Person,
        agent: "claude-code".into(),
        pays: Some(pays),
        runs_on: BotRunsOn::Cloud,
        ..Bot::default()
    }
}

/// The strip before the bot's accounts are read.
fn strip(bot: &Bot, facts: &PayFacts) -> Option<Strip> {
    super::strip(bot, facts, None)
}

fn budget(used_share: Option<f32>) -> PayFacts {
    PayFacts {
        plans_allowed: Some(true),
        budget: Some(BudgetWords {
            figure: "$4.10".into(),
            rest: "used of $20.00".into(),
            used_share,
            caption: "Your budget".into(),
        }),
        plan: None,
    }
}

#[test]
fn a_plan_bot_shows_this_computers_plan_only_on_the_main_account() {
    let facts = PayFacts {
        plan: Some(PlanWords {
            percent: 85,
            low: true,
            detail: "Session 85% used".into(),
        }),
        ..budget(Some(0.1))
    };
    let bot = claude_bot(BotPays::Plan);
    let gauge = |picked| super::strip(&bot, &facts, picked).unwrap().gauge;
    let used = Some(Gauge::Used { percent: 85, low: true });
    assert_eq!(gauge(None), used, "accounts not read yet: the main one");
    assert_eq!(gauge(Some("")), used);
    assert_eq!(
        gauge(Some("c_1")),
        Some(Gauge::Empty),
        "another account has no sign-in here"
    );
    let signed_out = super::strip(&bot, &budget(Some(0.1)), Some("")).unwrap();
    assert_eq!(
        signed_out.gauge,
        Some(Gauge::Empty),
        "no sign-in here: never the budget's number"
    );
}

#[test]
fn a_personal_claude_bot_can_change_who_pays() {
    let plan = strip(&claude_bot(BotPays::Plan), &budget(Some(0.5))).expect("a strip");
    assert_eq!((plan.payer, plan.locked), (Payer::Plan, None));
    // The desktop app names the agent `claude`: the same agent.
    let named = Bot {
        agent: "claude".into(),
        ..claude_bot(BotPays::Plan)
    };
    assert_eq!(strip(&named, &budget(None)).map(|strip| strip.locked), Some(None));
    let nexus = strip(&claude_bot(BotPays::Credits), &budget(Some(0.5))).expect("a strip");
    assert_eq!((nexus.payer, nexus.locked), (Payer::Budget, None));
    assert_eq!(
        nexus.gauge,
        Some(Gauge::Used {
            percent: 50,
            low: false
        })
    );
}

#[test]
fn the_choice_locks_on_the_budget_with_its_reason() {
    let facts = budget(None);
    let company = Bot {
        owner_kind: BotOwnerKind::Company,
        ..claude_bot(BotPays::Credits)
    };
    let codex = Bot {
        agent: "codex".into(),
        ..claude_bot(BotPays::Plan)
    };
    let plans_off = PayFacts {
        plans_allowed: Some(false),
        ..facts.clone()
    };
    let locked = |bot: &Bot, facts: &PayFacts| strip(bot, facts).map(|strip| (strip.payer, strip.locked));
    assert_eq!(locked(&company, &facts), Some((Payer::Budget, Some(COMPANY))));
    assert_eq!(
        strip(&company, &facts).unwrap().gauge,
        None,
        "a company bot has no gauge"
    );
    assert_eq!(locked(&codex, &facts), Some((Payer::Budget, Some(OTHER_AGENT))));
    assert_eq!(
        locked(&claude_bot(BotPays::Plan), &plans_off),
        Some((Payer::Budget, Some(PLANS_OFF)))
    );
    // Not known yet: the choice stays open, and Gateway refuses what the organization does not allow.
    let unknown = PayFacts::default();
    assert_eq!(locked(&claude_bot(BotPays::Plan), &unknown), Some((Payer::Plan, None)));
}

#[test]
fn a_bot_on_its_own_runner_has_no_strip() {
    let bot = Bot {
        runs_on: BotRunsOn::Byoc,
        ..claude_bot(BotPays::Plan)
    };
    assert_eq!(strip(&bot, &budget(None)), None);
}

#[test]
fn the_budget_gauge_turns_low_at_eighty_percent_and_stays_empty_unread() {
    let gauge = |share| strip(&claude_bot(BotPays::Credits), &budget(share)).unwrap().gauge;
    assert_eq!(
        gauge(Some(0.79)),
        Some(Gauge::Used {
            percent: 79,
            low: false
        })
    );
    assert_eq!(gauge(Some(0.8)), Some(Gauge::Used { percent: 80, low: true }));
    assert_eq!(
        gauge(Some(1.4)),
        Some(Gauge::Used {
            percent: 100,
            low: true
        })
    );
    assert_eq!(gauge(None), Some(Gauge::Empty), "a budget with no limit");
    let unread = strip(&claude_bot(BotPays::Credits), &PayFacts::default()).unwrap();
    assert_eq!(unread.gauge, Some(Gauge::Empty));
}

#[test]
fn the_accounts_list_the_main_one_first_and_check_the_pick() {
    let accounts = BotAccounts {
        main: true,
        extra: vec![("c_1".into(), "Work".into())],
        picked: "c_1".into(),
    };
    let rows = account_rows(&accounts);
    let names: Vec<_> = rows.iter().map(|row| (row.name.as_str(), row.picked)).collect();
    assert_eq!(names, [(MAIN_ACCOUNT, false), ("Work", true)]);
    let no_main = BotAccounts {
        main: false,
        ..accounts
    };
    assert_eq!(account_rows(&no_main).len(), 1);
}
