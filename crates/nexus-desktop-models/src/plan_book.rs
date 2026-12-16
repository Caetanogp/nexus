//! The app's one [`PlanBook`]: the composer's usage donut and Settings › Subscriptions show the limits it knows for
//! this computer's logins. Probes read into it on the UI thread; the workbench's reports ([`Emit::Plan`]) reach it
//! from its own threads. A remote computer's plans do not go through it.
//!
//! [`Emit::Plan`]: nexus_workbench::Emit::Plan

use std::time::Instant;

use nexus_workbench::event::SessionAgent;
use nexus_workbench::plan_book::{PlanBook, PlanReport, ResetBoundary};
use nexus_workbench::plans::PlanUsage;

/// The book, and the last reading of each login, so a launch can read a login's limits without a probe.
#[derive(Default)]
struct Book {
    book: PlanBook,
    readings: Vec<(PlanUsage, Instant)>,
}

impl Book {
    fn learn_at(&mut self, plans: &[PlanUsage], received: Instant) {
        for plan in plans {
            if !nexus_workbench::harness::harness(plan.agent).uses_plan_limits_for_launch() {
                continue;
            }
            match self
                .readings
                .iter_mut()
                .find(|(kept, _)| kept.agent == plan.agent && kept.account == plan.account)
            {
                Some(kept) => *kept = (plan.clone(), received),
                None => self.readings.push((plan.clone(), received)),
            }
        }
        self.book.read_at(plans, received);
    }

    fn latest(&self, agent: SessionAgent, account: &Option<String>) -> Option<&PlanUsage> {
        self.readings
            .iter()
            .find(|(plan, _)| plan.agent == agent && &plan.account == account)
            .map(|(plan, _)| plan)
    }
}

/// A probe's fresh readings, and the logins as now known. Only readings go in: what a view showed is not one, and
/// learning it again would undo [`forget`].
pub fn read(plans: &[PlanUsage]) -> Vec<PlanUsage> {
    with(|book| {
        book.learn_at(plans, Instant::now());
        book.book.shown(plans)
    })
}

/// A probe's fresh readings, for a view that shows more than they cover.
pub fn learn(plans: &[PlanUsage]) {
    with(|book| book.learn_at(plans, Instant::now()));
}

/// Learn the fresh part of a Settings check and show its full set of logins.
pub fn checked(fresh: &[PlanUsage], mut plans: Vec<PlanUsage>, started: Instant) -> Vec<PlanUsage> {
    with(|book| {
        let accepted: Vec<_> = fresh
            .iter()
            .filter(|plan| !book.book.excludes_probe(plan, started))
            .cloned()
            .collect();
        book.learn_at(&accepted, Instant::now());
        for plan in &mut plans {
            if book.book.excludes_probe(plan, started) {
                if let Some(current) = book.latest(plan.agent, &plan.account) {
                    *plan = current.clone();
                } else {
                    plan.clear_limit_reading();
                }
            }
        }
        book.book.shown(&plans)
    })
}

/// `plans` with what is known now.
pub fn shown(plans: &[PlanUsage]) -> Vec<PlanUsage> {
    with(|book| book.book.shown(plans))
}

/// The login's limits as known now (`account`: None for the agent's own login); None when this app never read it.
pub fn current(agent: SessionAgent, account: &Option<String>) -> Option<PlanUsage> {
    with(|book| {
        let reading = book.latest(agent, account)?;
        book.book.shown(std::slice::from_ref(reading)).into_iter().next()
    })
}

pub fn reported(report: &PlanReport) {
    with(|book| book.book.reported(report));
}

pub fn forget(agent: SessionAgent, account: Option<String>) {
    with(|book| {
        book.readings
            .retain(|(plan, _)| !(plan.agent == agent && plan.account == account));
        book.book.forget(agent, account);
    });
}

pub fn begin_reset(agent: SessionAgent, account: &Option<String>, boundary: ResetBoundary) {
    with(|book| book.book.begin_reset(agent, account, boundary));
}

pub fn cancel_reset(agent: SessionAgent, account: &Option<String>, boundary: ResetBoundary) {
    with(|book| book.book.cancel_reset(agent, account, boundary));
}

pub fn forget_before(agent: SessionAgent, account: &Option<String>, boundary: ResetBoundary) {
    with(|book| {
        book.readings.retain(|(plan, received)| {
            plan.agent != agent || &plan.account != account || !boundary.follows(plan.fetched_at, *received)
        });
        book.book.forget_before(agent, account, boundary);
    });
}

/// Grows when what is known changes.
pub fn changes() -> u64 {
    with(|book| book.book.changes())
}

#[cfg(not(test))]
fn with<T>(f: impl FnOnce(&mut Book) -> T) -> T {
    static BOOK: std::sync::LazyLock<std::sync::Mutex<Book>> = std::sync::LazyLock::new(Default::default);
    f(&mut BOOK.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
}

/// Each test thread has its own, so tests running together never see each other's plans.
#[cfg(test)]
fn with<T>(f: impl FnOnce(&mut Book) -> T) -> T {
    thread_local! {
        static BOOK: std::cell::RefCell<Book> = Default::default();
    }
    BOOK.with(|book| f(&mut book.borrow_mut()))
}

#[cfg(test)]
#[path = "plan_book_reset_tests.rs"]
mod reset_tests;

#[cfg(test)]
mod tests {
    use nexus_workbench::event::SessionAgent;
    use nexus_workbench::plans::{Limit, PlanUsage};

    pub(super) fn plan(account: Option<&str>, used: f64) -> PlanUsage {
        PlanUsage {
            agent: SessionAgent::Claude,
            account: account.map(String::from),
            email: Some("ada@example.com".into()),
            plan: Some("Claude Max".into()),
            signed_in: true,
            active: false,
            limits: vec![Limit {
                models: Vec::new(),
                label: "Session".into(),
                used_percent: used,
                resets_at: None,
            }],
            resets: None,
            error: None,
            no_reading: None,
            google_cloud: false,
            unavailable: false,
            source: nexus_workbench::plans::PlanSource::Live,
            fetched_at: None,
        }
    }

    #[cfg(feature = "grok")]
    #[test]
    fn grok_readings_show_in_settings_but_do_not_supply_launch_limits() {
        let agent = SessionAgent::Grok;
        let mut grok = PlanUsage {
            agent,
            email: None,
            ..plan(None, 100.)
        };
        grok.limits[0].label = "Weekly".into();
        assert_eq!(super::read(std::slice::from_ref(&grok)), [grok.clone()]);
        assert_eq!(super::current(agent, &None), None);

        grok.limits.clear();
        assert_eq!(super::read(std::slice::from_ref(&grok)), [grok.clone()]);
        assert_eq!(super::shown(std::slice::from_ref(&grok)), [grok]);
    }

    #[cfg(feature = "grok")]
    #[test]
    fn a_grok_session_report_updates_the_display_without_feeding_auto_routing() {
        let agent = SessionAgent::Grok;
        let mut old = PlanUsage {
            agent,
            email: None,
            plan: Some("Free".into()),
            fetched_at: Some(1),
            source: nexus_workbench::plans::PlanSource::Cached { checked_at: 1 },
            ..plan(None, 3.)
        };
        old.limits[0].label = "Weekly".into();
        super::read(std::slice::from_ref(&old));
        let before = super::changes();
        let mut live = old.clone();
        live.plan = Some("Premium".into());
        live.source = nexus_workbench::plans::PlanSource::Live;
        live.fetched_at = Some(2);
        live.limits[0].used_percent = 9.;
        super::reported(&nexus_workbench::plan_book::PlanReport {
            agent,
            account: None,
            limits: live.limits.clone(),
            at: 2,
            snapshot: Some(Box::new(live.clone())),
        });
        assert!(super::changes() > before);
        assert_eq!(super::shown(std::slice::from_ref(&old)), [live.clone()]);
        assert_eq!(super::shown(&[PlanUsage::signed_out(agent, None)]), [live]);
        let fallback = PlanUsage {
            source: nexus_workbench::plans::PlanSource::Cached { checked_at: 3 },
            ..old
        };
        assert_eq!(
            super::shown(std::slice::from_ref(&fallback)),
            std::slice::from_ref(&fallback)
        );
        assert_eq!(super::current(agent, &None), None);
        let signed_out = PlanUsage {
            fetched_at: Some(4),
            ..PlanUsage::signed_out(agent, None)
        };
        assert_eq!(
            super::read(std::slice::from_ref(&signed_out)),
            std::slice::from_ref(&signed_out)
        );
        assert_eq!(
            super::shown(std::slice::from_ref(&signed_out)),
            std::slice::from_ref(&signed_out)
        );
    }

    #[test]
    fn a_launch_reads_each_login_s_last_limits_and_none_for_a_login_never_read() {
        assert_eq!(super::current(SessionAgent::Claude, &None), None);
        super::read(&[plan(None, 20.0), plan(Some("work"), 100.0)]);
        let own = super::current(SessionAgent::Claude, &None).expect("read");
        assert_eq!(own.limits[0].used_percent, 20.0);
        let work = super::current(SessionAgent::Claude, &Some("work".into())).expect("read");
        assert_eq!(work.limits[0].used_percent, 100.0);
        super::learn(&[plan(None, 70.0)]);
        let again = super::current(SessionAgent::Claude, &None).expect("read");
        assert_eq!(again.limits[0].used_percent, 70.0);
        assert_eq!(super::current(SessionAgent::Codex, &None), None);
    }

    #[test]
    fn a_forgotten_login_has_no_reading_until_it_is_read_again() {
        super::read(&[plan(Some("work"), 100.0), plan(None, 30.0)]);
        super::forget(SessionAgent::Claude, Some("work".into()));
        assert_eq!(super::current(SessionAgent::Claude, &Some("work".into())), None);
        assert!(super::current(SessionAgent::Claude, &None).is_some());
        super::read(&[plan(Some("work"), 0.0)]);
        let fresh = super::current(SessionAgent::Claude, &Some("work".into())).expect("read again");
        assert_eq!(fresh.limits[0].used_percent, 0.0);
    }
}
