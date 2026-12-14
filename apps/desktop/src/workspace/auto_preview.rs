//! Check fresh local-server activity, then offer its ready URL to Follow / Manual navigation.
//! Readiness does not select a tool or change execution permissions.

use gpui_kit::*;

use super::{View, Workspace};
use crate::side::browser::auto_preview::{self, Offer};

pub(super) use nexus_desktop_code_view::auto_browser::AutoBrowser;

impl Workspace {
    /// Check readiness off the UI thread. The navigation setting filters automatic selection, not background evidence.
    pub(super) fn check_preview(&mut self, thread: String, offer: Offer, cx: &mut Context<Self>) {
        let revision = self.navigation(&thread).revision;
        let View::Code(view) = &mut self.view else {
            return;
        };
        if view.id != thread {
            return;
        }
        // A server's session: its dev server is the server's, checked through an SSH forward. A cloud machine's
        // previews come from its Cloud panel only.
        let machines = crate::machines::get();
        let server = match machines.machine_of(&thread) {
            None => None,
            Some(machine) if machines.is_server(&machine) => {
                Some(crate::side::browser::server_preview::ServerPreview::new(&machine).opener)
            }
            Some(_) => {
                view.auto_browser.tracker().release(&offer);
                return;
            }
        };
        let url = offer.url.clone();
        let checked = offer.clone();
        let job = crate::code_run::runtime().spawn(async move {
            let (within, every) = (auto_preview::READY_WITHIN, auto_preview::ASK_EVERY);
            match server {
                Some(opener) => {
                    let probe = |url| {
                        let opener = opener.clone();
                        async move { crate::side::browser::server_preview::probe(opener, url).await.0 }
                    };
                    auto_preview::wait_ready(probe, &url, within, every).await
                }
                None => auto_preview::wait_ready(nexus_browser::preview::probe, &url, within, every).await,
            }
        });
        let abort = job.abort_handle();
        let task = cx.spawn(async move |this, cx| {
            let ready = job.await.unwrap_or(false);
            this.update(cx, |this, cx| this.preview_checked(&thread, offer, revision, ready, cx))
                .ok();
        });
        view.auto_browser.checking(task, abort, checked);
    }

    /// The check of `offer` on `thread` ended. A server that answered while its offer was current is offered to the
    /// Workbench now, without changing Manual or reopening a hidden pane. One that did not answer in time lets a later
    /// result offer it again. A draft offers nothing. The finished check stays until the next one: dropping it here
    /// would cancel this very task.
    pub(super) fn preview_checked(
        &mut self,
        thread: &str,
        offer: Offer,
        revision: u64,
        ready: bool,
        cx: &mut Context<Self>,
    ) {
        let View::Code(view) = &mut self.view else {
            return;
        };
        if view.id != thread {
            return;
        }
        let draft = view.is_draft();
        let tracker = view.auto_browser.tracker();
        if !ready {
            tracker.release(&offer);
            return;
        }
        if draft {
            tracker.dismiss();
            return;
        }
        if !tracker.accept(&offer) {
            return;
        }
        self.offer_workbench_at(
            super::side_pane::navigation::Target::Preview(offer.url),
            true,
            revision,
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::super::side_pane::navigation::Target;
    use super::super::{Auth, View, Workspace};
    use super::AutoBrowser;
    use crate::side::browser::auto_preview::Signal;
    use gpui_kit::{Task, TestAppContext};

    const URL: &str = "http://localhost:5173/";

    /// The server's check lands: the Workbench has its address at once, with no frame drawn in between.
    #[gpui_kit::test]
    fn a_server_that_answers_is_offered_when_its_check_ends(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (gateway, _gateway_events) = crate::gateway::Gateway::start();
        let (_send, events) = futures::channel::mpsc::unbounded();
        let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
        let (workspace, cx) = cx.add_window_view(|window, cx| {
            let mut workspace = Workspace::with_machine_source(
                std::sync::Arc::new(gateway),
                events,
                arrivals,
                false,
                crate::workspace::machine_source::MachineSource::isolated(),
                window,
                cx,
            );
            workspace._code_poll = Task::ready(());
            workspace.auth = Auth::SignedIn;
            workspace
        });
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.fixture_select_code_browser("s1", window, cx);
            let View::Code(view) = &mut workspace.view else {
                panic!("a Code session");
            };
            view.auto_browser = AutoBrowser::new(true);
            let signals = [
                Signal::Turn(1),
                Signal::Server {
                    seq: 2,
                    url: URL.into(),
                },
            ];
            let offer = view.auto_browser.observe(&signals, 2).expect("a server offer");
            let revision = workspace.navigation("s1").revision;
            workspace.preview_checked("s1", offer.clone(), revision, true, cx);
            assert_eq!(
                workspace.navigation("s1").latest,
                Some(Target::Preview(URL.into())),
                "offered as the check ends"
            );
            // Once per turn: the same offer again opens nothing more.
            workspace.navigation("s1").latest = None;
            workspace.preview_checked("s1", offer, revision, true, cx);
            assert_eq!(workspace.navigation("s1").latest, None);
        });
    }
}
