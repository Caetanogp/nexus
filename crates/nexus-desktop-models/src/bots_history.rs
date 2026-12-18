//! A bot's History tab: its runs, 20 to a page ([`crate::bot_runs`] keeps the paging). Part of [`Bots`]: the tab holds
//! a [`HistoryWatch`] from [`Bots::watch_history`] while it shows, reads [`Bots::history`], and turns pages with
//! [`Bots::history_older`] and [`Bots::history_newer`].
//!
//! While the tab shows page 1, it reads the newest runs again every few seconds (slower while no Nexus window has the
//! focus), so a new run comes in at the top. Other pages stay as they were read. Dropping the watch stops the reads.

use std::rc::{Rc, Weak};
use std::time::Duration;

use gpui_kit::Context;
use nexus_client::bots;
use nexus_desktop_services::wakeups;

use super::{Bots, BotsEvent, Call};
use crate::bot_runs::{Ask, History};

/// How often page 1 reads the newest runs while a Nexus window has the focus.
pub const FOLLOW_EVERY: Duration = Duration::from_secs(5);

/// Held while a bot's History tab shows: page 1 follows new runs until it is dropped.
pub struct HistoryWatch(#[allow(dead_code)] Rc<()>);

impl Bots {
    /// Bot `id`'s History, once [`Bots::watch_history`] started it.
    pub fn history(&self, id: &str) -> Option<&History> {
        self.history.get(id)
    }

    /// The History tab of bot `id` shows: read its newest runs, and follow them while the watch lives.
    pub fn watch_history(&mut self, id: &str, cx: &mut Context<Self>) -> HistoryWatch {
        let watch = Rc::new(());
        self.history_watches.insert(id.into(), Rc::downgrade(&watch));
        self.read_history_head(id, cx);
        HistoryWatch(watch)
    }

    /// Read bot `id`'s newest runs again: the first read, or Try again after it failed.
    pub fn read_history_head(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(request) = self
            .gateway
            .as_ref()
            .map(|gateway| gateway.read(path(id, History::head_ask())))
        else {
            return;
        };
        self.history.entry(id.into()).or_default().start();
        let key = id.to_string();
        self.call(Call::History(key.clone()), request, cx, move |this, answer, cx| {
            let history = this.history.entry(key.clone()).or_default();
            match answer {
                Ok(value) => history.take_head(bots::read_run_page(&value)),
                Err(line) => {
                    let refresh = history.read();
                    history.fail(line, refresh);
                }
            }
            cx.emit(BotsEvent::History(key.clone()));
            this.follow_history(&key, cx);
        });
        cx.notify();
    }

    /// Show bot `id`'s next older page: at once when it is held, else after a read.
    pub fn history_older(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(history) = self.history.get_mut(id) else {
            return;
        };
        let Some(ask) = history.older() else {
            self.calls.remove(&Call::HistoryFollow(id.into()));
            cx.emit(BotsEvent::History(id.into()));
            cx.notify();
            return;
        };
        let Some(request) = self.gateway.as_ref().map(|gateway| gateway.read(path(id, ask))) else {
            return;
        };
        self.calls.remove(&Call::HistoryFollow(id.into()));
        let key = id.to_string();
        self.call(Call::HistoryOlder(key.clone()), request, cx, move |this, answer, cx| {
            let Some(history) = this.history.get_mut(&key) else {
                return;
            };
            match answer {
                Ok(value) => history.take_older(bots::read_run_page(&value)),
                Err(line) => history.fail(line, false),
            }
            cx.emit(BotsEvent::History(key.clone()));
            // A failed read leaves page 1 on screen: it follows new runs again.
            this.follow_history(&key, cx);
        });
        cx.emit(BotsEvent::History(id.into()));
        cx.notify();
    }

    /// Show bot `id`'s next newer page. Back on page 1, it follows new runs again.
    pub fn history_newer(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.history.get_mut(id).is_some_and(History::newer) {
            return;
        }
        if self.history.get(id).is_some_and(History::live) {
            self.read_history_head(id, cx);
        }
        cx.emit(BotsEvent::History(id.into()));
        cx.notify();
    }

    /// While bot `id`'s History shows page 1, read it again after a while. One wait at a time per bot.
    fn follow_history(&mut self, id: &str, cx: &mut Context<Self>) {
        let call = Call::HistoryFollow(id.to_string());
        let watched = self
            .history_watches
            .get(id)
            .is_some_and(|watch| watch.strong_count() > 0);
        if !watched || !self.history.get(id).is_some_and(History::live) {
            self.calls.remove(&call);
            return;
        }
        if self.calls.contains_key(&call) {
            return;
        }
        let (key, org) = (id.to_string(), self.org.clone());
        let task = cx.spawn(async move |this, cx| {
            let wait = wakeups::pace(FOLLOW_EVERY, cx);
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| {
                this.calls.remove(&Call::HistoryFollow(key.clone()));
                let watched = this
                    .history_watches
                    .get(&key)
                    .is_some_and(|watch| watch.strong_count() > 0);
                let live = this.history.get(&key).is_some_and(History::live);
                if this.org == org && watched && live {
                    this.read_history_head(&key, cx);
                }
            });
        });
        self.calls.insert(call, task);
    }
}

fn path(id: &str, ask: Ask) -> String {
    bots::runs(id, Some(ask.limit), ask.before.as_deref())
}

/// The watches of the bots whose History shows.
pub(super) type Watches = std::collections::HashMap<String, Weak<()>>;
