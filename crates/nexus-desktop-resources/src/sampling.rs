//! Samples every process while a Resources page is open, on the background executor. One [`Sampling`] serves every
//! window's page ([`Sampling::shared`]): the pages hold it, and when the last one closes, the entity drops, its task
//! with it, and sampling stops. Each sample keeps the processes in full for the session sheet
//! ([`nexus_resources::breakdown`]) and adds a point to the ten minutes of history the sparklines read.
//!
//! Sampling pauses while no Nexus window is visible (all minimised, hidden or covered), and primes again when one
//! shows.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui_kit::{
    App, AppContext as _, AsyncApp, Context, Entity, EventEmitter, Global, Subscription, Task, WeakEntity, WindowId,
};
use nexus_resources::breakdown::{Usage, rolled_up};
use nexus_resources::history::{History, Point};
use nexus_resources::{ProcSample, Sampler, SystemUsage};

/// How often the page samples while a Nexus window has the focus. The design says "every few seconds".
pub const EVERY: Duration = Duration::from_secs(2);
/// The first sample only primes the counters, so the second comes sooner.
const PRIME: Duration = Duration::from_millis(700);
/// While paused, how often the sampler looks again without a window's signal: a window opened since has no observer.
const PAUSED_CHECK: Duration = nexus_desktop_services::wakeups::UNFOCUSED;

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
    /// Sampling paused: no Nexus window is visible.
    Paused,
    /// A window showed again; the next sample primes the counters.
    Resumed,
    /// Sampling stopped: this computer has no process table to read (not Linux), or reading it failed.
    Failed(String),
}

/// The app's one sampler, while a page holds it.
struct SharedSampling(WeakEntity<Sampling>);

impl Global for SharedSampling {}

/// The pages' sampler: started by [`Sampling::new`], stopped by dropping it.
pub struct Sampling {
    latest: Option<Latest>,
    history: History,
    /// Each subsession's parent (child → parent), from the app's session list.
    parents: Arc<HashMap<String, String>>,
    error: Option<String>,
    paused: bool,
    /// Each window's visibility observer.
    windows: HashMap<WindowId, Subscription>,
    /// Wakes the paused loop when a window shows.
    wake: Option<UnboundedSender<()>>,
    _task: Option<Task<()>>,
}

impl EventEmitter<SamplingEvent> for Sampling {}

impl Sampling {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut this = Self::idle();
        let (wake, woken) = unbounded();
        this.wake = Some(wake);
        this._task = Some(cx.spawn(async move |this, cx| Self::run(this, woken, cx).await));
        this
    }

    /// The app's sampler: the one another page holds, or a new one. Each window's page subscribes to it, so two
    /// windows read `/proc` once.
    pub fn shared(cx: &mut App) -> Entity<Self> {
        if let Some(sampling) = cx.try_global::<SharedSampling>().and_then(|shared| shared.0.upgrade()) {
            return sampling;
        }
        let sampling = cx.new(Self::new);
        cx.set_global(SharedSampling(sampling.downgrade()));
        sampling
    }

    /// A sampler that never samples: for tests and for a page drawn from given numbers.
    pub fn idle() -> Self {
        Self {
            latest: None,
            history: History::default(),
            parents: Arc::default(),
            error: None,
            paused: false,
            windows: HashMap::new(),
            wake: None,
            _task: None,
        }
    }

    async fn run(this: WeakEntity<Self>, mut woken: UnboundedReceiver<()>, cx: &mut AsyncApp) {
        let mut sampler = Some(Sampler::new(None).io_for_nexus_only());
        let mut wait = Duration::ZERO;
        loop {
            cx.background_executor().timer(wait).await;
            let Ok((hidden, resumed)) = this.update(cx, |this, cx| {
                this.watch_windows(cx);
                let hidden = all_hidden(cx);
                let resumed = this.paused && !hidden;
                this.set_paused(hidden, cx);
                (hidden, resumed)
            }) else {
                // The last page closed.
                return;
            };
            if hidden {
                // Signals from before the pause are stale.
                while woken.try_recv().is_ok() {}
                let check = Box::pin(cx.background_executor().timer(PAUSED_CHECK));
                futures::future::select(woken.next(), check).await;
                wait = Duration::ZERO;
                continue;
            }
            let Some(mut taken) = sampler.take() else { return };
            if resumed {
                // Rates across the pause would average over it: prime again.
                taken.restart();
            }
            let parents = match this.read_with(cx, |this, _| this.parents.clone()) {
                Ok(parents) => parents,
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

    /// Observes each open window's visibility, so a window that shows wakes a paused sampler.
    fn watch_windows(&mut self, cx: &mut Context<Self>) {
        let open = cx.windows();
        self.windows
            .retain(|id, _| open.iter().any(|handle| handle.window_id() == *id));
        let Some(wake) = &self.wake else { return };
        for handle in open {
            if self.windows.contains_key(&handle.window_id()) {
                continue;
            }
            let wake = wake.clone();
            let observed = handle.update(cx, |_, window, _| {
                window.observe_window_visibility(move |visibility, _, _| {
                    if visibility.is_visible() {
                        wake.unbounded_send(()).ok();
                    }
                })
            });
            if let Ok(subscription) = observed {
                self.windows.insert(handle.window_id(), subscription);
            }
        }
    }

    /// Pauses or resumes, and says so once per change.
    pub fn set_paused(&mut self, paused: bool, cx: &mut Context<Self>) {
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        cx.emit(if paused {
            SamplingEvent::Paused
        } else {
            SamplingEvent::Resumed
        });
        cx.notify();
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

    /// Whether the sampler still runs: false once it is dropped by its page or stopped by an error. A paused
    /// sampler still runs.
    pub fn running(&self) -> bool {
        self._task.is_some() && self.error.is_none()
    }

    /// Whether sampling waits for a Nexus window to show: "Paused while Nexus is in the background".
    pub fn paused(&self) -> bool {
        self.paused
    }
}

/// Whether the app has windows and none of them is visible. A window that cannot be read now counts as visible.
fn all_hidden(cx: &mut App) -> bool {
    let windows = cx.windows();
    !windows.is_empty()
        && windows
            .into_iter()
            .all(|handle| handle.update(cx, |_, window, _| !window.is_visible()).unwrap_or(false))
}

#[cfg(test)]
#[path = "sampling_tests.rs"]
mod tests;
