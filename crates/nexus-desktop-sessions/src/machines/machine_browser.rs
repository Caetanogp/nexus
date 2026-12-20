//! A cloud machine's own browser, as the app sees it (`nexus_workbench::browser_routing::machine`). The machine's host
//! pushes a session's tabs after each agent action ([`heard`]), and the app keeps the latest per session
//! ([`machine_tabs`]). A session's Browser tab asks for a frame with [`Machines::browser_frame`], only from a connected
//! host that runs the browser, so a sleeping machine never wakes for one.

use nexus_task::SpawnBoxed;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use futures::channel::oneshot;
use nexus_remote::client::Pushed;
use nexus_workbench::browser_routing::machine::{EVENT, FEATURE, FRAME_CALL, Frame, FrameAsk, Tabs};

use super::Machines;

/// Each session's tabs on its machine's browser, by session, with the machine that pushed them.
static TABS: LazyLock<Mutex<HashMap<String, (String, Tabs)>>> = LazyLock::new(Mutex::default);

/// Keeps machine `machine`'s push when it is its browser's tabs. True when it was. An older push (a lower `seq`) from the
/// same machine is dropped.
pub(super) fn heard(machine: &str, push: &Pushed) -> bool {
    if push.event != EVENT {
        return false;
    }
    if let Ok(tabs) = serde_json::from_value::<Tabs>(push.payload.clone())
        && let Ok(mut held) = TABS.lock()
    {
        let newer = held
            .get(&tabs.thread)
            .is_none_or(|(of, old)| of != machine || old.seq < tabs.seq);
        if newer {
            held.insert(tabs.thread.clone(), (machine.to_string(), tabs));
        }
    }
    true
}

/// Session `thread`'s tabs on machine `machine`'s browser, as last pushed. None: no browser ran for it yet.
pub fn machine_tabs(machine: &str, thread: &str) -> Option<Tabs> {
    let held = TABS.lock().ok()?;
    let (of, tabs) = held.get(thread)?;
    (of == machine).then(|| tabs.clone())
}

impl Machines {
    /// A frame of tab `tab` (else the active one) of session `thread`'s browser on cloud machine `machine`. Only a
    /// connected host that runs the browser is asked.
    pub fn browser_frame(
        &self,
        machine: &str,
        thread: &str,
        tab: Option<String>,
    ) -> oneshot::Receiver<Result<Frame, String>> {
        let (answer, answered) = oneshot::channel();
        if !self.has_feature(machine, FEATURE) {
            let _ = answer.send(Err("The machine's browser is not reachable now.".into()));
            return answered;
        }
        let remote = match self.remote(machine) {
            Ok(remote) => remote,
            Err(error) => {
                let _ = answer.send(Err(error));
                return answered;
            }
        };
        let ask = FrameAsk {
            thread: thread.into(),
            tab,
        };
        self.runtime.spawn_boxed(async move {
            let result = match serde_json::to_value(ask) {
                Ok(args) => remote
                    .call(FRAME_CALL, args)
                    .await
                    .map_err(String::from)
                    .and_then(|value| {
                        serde_json::from_value::<Frame>(value).map_err(|error| format!("Not a frame: {error}."))
                    }),
                Err(error) => Err(error.to_string()),
            };
            let _ = answer.send(result);
        });
        answered
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn push(thread: &str, seq: u64, url: &str) -> Pushed {
        Pushed {
            event: EVENT.into(),
            payload: json!({"thread": thread, "seq": seq, "active": "t1",
                "tabs": [{"tab": "t1", "url": url, "title": "", "loading": false}]}),
        }
    }

    #[test]
    fn the_latest_tabs_of_each_session_are_kept_for_its_own_machine() {
        let thread = "machine-browser-test-thread";
        assert!(heard("m1", &push(thread, 2, "https://b.example/")));
        assert!(
            heard("m1", &push(thread, 1, "https://a.example/")),
            "an older push is the browser's still"
        );
        let tabs = machine_tabs("m1", thread).expect("tabs");
        assert_eq!(tabs.tabs[0].url, "https://b.example/", "the older push is dropped");
        assert!(machine_tabs("m2", thread).is_none(), "another machine's session");
        assert!(!heard(
            "m1",
            &Pushed {
                event: "wb:event".into(),
                payload: json!({})
            }
        ));
    }
}
