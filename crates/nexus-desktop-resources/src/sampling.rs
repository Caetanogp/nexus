//! Samples every process while the Resources page is open, on the background executor. The page holds the
//! [`Sampling`] entity: when the page closes, the entity drops, its task with it, and sampling stops. Each sample
//! keeps the processes in full for the session sheet ([`nexus_resources::breakdown`]) and adds a point to the ten
//! minutes of history the sparklines read.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{AsyncApp, Context, EventEmitter, Task, WeakEntity};
use nexus_resources::breakdown::{Usage, rolled_up};
use nexus_resources::history::{History, Point};
use nexus_resources::{ProcSample, Sampler, SystemUsage};

/// How often the page samples while a Nexus window has the focus. The design says "every few seconds".
pub const EVERY: Duration = Duration::from_secs(2);
/// The first sample only primes the counters, so the second comes sooner.
const PRIME: Duration = Duration::from_millis(700);

/// The latest sample.
#[derive(Clone, Debug, Default)]
pub struct Latest {
    pub system: SystemUsage,
    /// Every process, in full.
    pub procs: Arc<Vec<ProcSample>>,
    /// Each session's use, its subsessions rolled up.
    pub sessions: Arc<HashMap<String, Usage>>,
}

/// What the sampler says changed.
#[derive(Clone, Debug, PartialEq)]
pub enum SamplingEvent {
    /// A new sample landed.
    Sampled,
    /// Sampling stopped: this computer has no process table to read (not Linux), or reading it failed.
    Failed(String),
}

/// The page's sampler: started by [`Sampling::new`], stopped by dropping it.
pub struct Sampling {
    latest: Option<Latest>,
    history: History,
    /// Each subsession's parent (child → parent), from the app's session list.
    parents: Arc<HashMap<String, String>>,
    error: Option<String>,
    _task: Option<Task<()>>,
}

impl EventEmitter<SamplingEvent> for Sampling {}

impl Sampling {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut this = Self::idle();
        this._task = Some(cx.spawn(async move |this, cx| Self::run(this, cx).await));
        this
    }

    /// A sampler that never samples: for tests and for a page drawn from given numbers.
    pub fn idle() -> Self {
        Self {
            latest: None,
            history: History::default(),
            parents: Arc::default(),
            error: None,
            _task: None,
        }
    }

    async fn run(this: WeakEntity<Self>, cx: &mut AsyncApp) {
        let mut sampler = Some(Sampler::new(None));
        let mut wait = Duration::ZERO;
        loop {
            cx.background_executor().timer(wait).await;
            let Some(mut taken) = sampler.take() else { return };
            let parents = match this.read_with(cx, |this, _| this.parents.clone()) {
                Ok(parents) => parents,
                // The page closed.
                Err(_) => return,
            };
            let (taken, sampled) = cx
                .background_executor()
                .spawn(async move {
                    let sampled = taken.sample_procs().map(|(snapshot, procs)| {
                        let sessions = rolled_up(&procs, &parents);
                        (snapshot, procs, sessions)
                    });
                    (taken, sampled)
                })
                .await;
            sampler = Some(taken);
            let primed = match sampled {
                Ok((snapshot, procs, sessions)) => {
                    let primed = snapshot.interval_ms > 0;
                    let kept = this.update(cx, |this, cx| {
                        if primed {
                            this.land(snapshot.t, snapshot.system, procs, sessions);
                            cx.emit(SamplingEvent::Sampled);
                            cx.notify();
                        }
                    });
                    if kept.is_err() {
                        return;
                    }
                    primed
                }
                Err(error) => {
                    log::info!("resources page: sampling stopped: {error}");
                    this.update(cx, |this, cx| {
                        this.error = Some(error.to_string());
                        cx.emit(SamplingEvent::Failed(error.to_string()));
                        cx.notify();
                    })
                    .ok();
                    return;
                }
            };
            wait = if primed {
                nexus_desktop_services::wakeups::pace(EVERY, cx)
            } else {
                PRIME
            };
        }
    }

    /// Keeps a sample as the latest and adds it to the history.
    pub fn land(&mut self, t: u64, system: SystemUsage, procs: Vec<ProcSample>, sessions: HashMap<String, Usage>) {
        self.history.push(Point {
            t,
            cpu_busy: system.cpu_busy,
            sessions: sessions.clone(),
        });
        self.latest = Some(Latest {
            system,
            procs: Arc::new(procs),
            sessions: Arc::new(sessions),
        });
    }

    /// Each subsession's parent, so the next samples roll subsessions up into it.
    pub fn set_parents(&mut self, parents: HashMap<String, String>) {
        self.parents = Arc::new(parents);
    }

    pub fn parents(&self) -> &HashMap<String, String> {
        &self.parents
    }

    /// None until the first sample with rates (about a second after the page opens).
    pub fn latest(&self) -> Option<&Latest> {
        self.latest.as_ref()
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    /// Why sampling stopped, if it did.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether the sampler still runs: false once it is dropped by its page or stopped by an error.
    pub fn running(&self) -> bool {
        self._task.is_some() && self.error.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{AppContext as _, TestAppContext};

    #[gpui_kit::test]
    async fn samples_this_computer_until_the_page_drops_it(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let sampling = cx.new(Sampling::new);
        // Real reads of /proc run on the background executor; give them real time.
        for _ in 0..40 {
            if sampling.read_with(cx, |sampling, _| {
                sampling.latest().is_some() || sampling.error().is_some()
            }) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
            cx.executor().advance_clock(Duration::from_millis(800));
            cx.run_until_parked();
        }
        sampling.read_with(cx, |sampling, _| {
            if cfg!(target_os = "linux") {
                let latest = sampling.latest().expect("a sample on Linux");
                assert!(latest.system.cpus > 0);
                assert!(latest.procs.iter().any(|process| process.pid == std::process::id()));
                assert_eq!(sampling.history().len(), 1);
            } else {
                assert!(sampling.error().is_some());
            }
        });
        drop(sampling);
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn a_landed_sample_is_the_latest_and_in_the_history(cx: &mut TestAppContext) {
        let sampling = cx.new(|_| Sampling::idle());
        sampling.update(cx, |sampling, _| {
            let usage = Usage {
                rss_mb: 300,
                ..Usage::default()
            };
            sampling.land(
                1_000,
                SystemUsage {
                    cpu_busy: 40.0,
                    ..SystemUsage::default()
                },
                Vec::new(),
                HashMap::from([("t_a".to_string(), usage)]),
            );
            assert_eq!(sampling.latest().map(|latest| latest.sessions["t_a"].rss_mb), Some(300));
            assert_eq!(sampling.history().cpu_last_minute(), Some(40.0));
            assert!(!sampling.running());
        });
    }
}
