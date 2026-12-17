use nexus_client::bots::{Bot, BotOwnerKind, BotPays, BotRunsOn};
use nexus_workbench::event::SessionAgent;
use nexus_workbench::plans::PlanUsage;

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

/// The gauge before the bot's account is read.
fn strip(bot: &Bot, facts: &PayFacts) -> Option<Strip> {
    super::strip(bot, facts, None)
}

fn budget(used_share: Option<f32>) -> PayFacts {
    PayFacts {
        plans_allowed: Some(true),
        org: "Acme".into(),
        budget: Some(BudgetWords {
            figure: "$4.10".into(),
            rest: "used of $20.00".into(),
            used_share,
            caption: "Your budget".into(),
        }),
        logins: None,
    }
}

/// A login on this computer, its cloud state and its 5-hour share used.
fn login(account: Option<&str>, cloud: OnCloud, percent: i64) -> BotLogin {
    BotLogin {
        plan: PlanUsage {
            signed_in: true,
            ..PlanUsage::signed_out(SessionAgent::Claude, account.map(String::from))
        },
        cloud,
        gauge: Some(PlanWords { percent, low: false }),
    }
}

#[test]
fn a_plan_bot_shows_its_own_logins_usage() {
    let facts = PayFacts {
        logins: Some(vec![
            login(None, OnCloud::Ready(String::new()), 46),
            login(Some("a_2"), OnCloud::Ready("c_2".into()), 4),
            login(Some("a_3"), OnCloud::NotSetUp, 90),
        ]),
        ..budget(Some(0.1))
    };
    let bot = claude_bot(BotPays::Plan);
    let gauge = |picked| super::strip(&bot, &facts, picked).unwrap().gauge;
    let used = |percent| Some(Gauge::Used { percent, low: false });
    assert_eq!(gauge(None), used(46), "no pin, no active login read: the agent's own");
    assert_eq!(gauge(Some("")), used(46));
    assert_eq!(gauge(Some("a_2")), used(4), "another login: its own usage");
    assert_eq!(
        gauge(Some("a_9")),
        Some(Gauge::Empty),
        "a login no longer on this computer: never a guess"
    );
    let unread = super::strip(&bot, &budget(Some(0.1)), Some("")).unwrap();
    assert_eq!(unread.gauge, Some(Gauge::Empty), "never the budget's number");
}

/// With no pin, the bot follows the login new sessions start on (issue #1816).
#[test]
fn a_bot_with_no_pin_follows_new_sessions() {
    let mut work = login(Some("a_2"), OnCloud::Ready("c_2".into()), 4);
    work.plan.active = true;
    let facts = PayFacts {
        logins: Some(vec![login(None, OnCloud::Ready(String::new()), 46), work]),
        ..budget(None)
    };
    let followed = bot_login(&facts, None).map(|login| login_key(&login.plan));
    assert_eq!(followed, Some("a_2"));
    let pinned = bot_login(&facts, Some("")).map(|login| login_key(&login.plan));
    assert_eq!(pinned, Some(""), "a pin holds");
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
    assert_eq!(locked(&company, &facts), Some((Payer::Budget, Some(Lock::Company))));
    assert_eq!(
        strip(&company, &facts).unwrap().gauge,
        None,
        "a company bot has no gauge"
    );
    assert_eq!(locked(&codex, &facts), Some((Payer::Budget, Some(Lock::Agent))));
    let claude = claude_bot(BotPays::Plan);
    assert_eq!(locked(&claude, &plans_off), Some((Payer::Budget, Some(Lock::PlansOff))));
    // Not known yet: the choice stays open, and Gateway refuses what the organization does not allow.
    assert_eq!(locked(&claude, &PayFacts::default()), Some((Payer::Plan, None)));
}

#[test]
fn a_locked_choice_says_why_in_the_organizations_words() {
    let codex = Bot {
        agent: "codex".into(),
        ..claude_bot(BotPays::Plan)
    };
    let claude = claude_bot(BotPays::Plan);
    assert_eq!(
        lock_reason(Lock::Agent, &codex, "Acme"),
        "A bot can't run on a ChatGPT plan yet."
    );
    assert_eq!(
        lock_reason(Lock::PlansOff, &claude, "Acme"),
        "Claude plan is off for Acme."
    );
    assert_eq!(
        lock_reason(Lock::PlansOff, &claude, ""),
        "Claude plan is off for your organization."
    );
    assert_eq!(
        lock_reason(Lock::Company, &claude, "Acme"),
        "A company bot runs on Acme's budget."
    );
    assert_eq!(budget_name(""), "Team budget");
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

/// A run note sets up the login the bot's run takes, in place; with no Claude login here, it signs in.
#[test]
fn a_run_note_sets_up_the_login_the_run_takes() {
    let facts = |logins: Vec<BotLogin>| PayFacts {
        logins: Some(logins),
        ..budget(None)
    };
    let own = |cloud| login(None, cloud, 10);
    let mut active = login(Some("a_2"), OnCloud::NotSetUp, 10);
    active.plan.active = true;

    assert_eq!(plan_fix(&budget(None), Some("")), PlanFix::Unread);
    assert_eq!(plan_fix(&facts(Vec::new()), Some("")), PlanFix::SignIn);
    assert_eq!(
        plan_fix(&facts(vec![own(OnCloud::Ready(String::new()))]), Some("")),
        PlanFix::Ready("Your Claude login".into())
    );
    assert!(
        matches!(
            plan_fix(&facts(vec![active.clone(), own(OnCloud::NotSetUp)]), Some("")),
            PlanFix::SetUp { login, .. } if login.account.is_none()
        ),
        "the pinned login: the agent's own"
    );
    assert!(
        matches!(
            plan_fix(&facts(vec![own(OnCloud::NotSetUp), active.clone()]), None),
            PlanFix::SetUp { login, .. } if login.account.as_deref() == Some("a_2")
        ),
        "no pin: the one new sessions start on"
    );
    assert_eq!(
        plan_fix(&facts(vec![own(OnCloud::SettingUp)]), None),
        PlanFix::SettingUp
    );
}
