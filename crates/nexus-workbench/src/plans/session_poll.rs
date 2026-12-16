//! Drive optional plan polling alongside the agent's output.

use crate::driver::Out;
use crate::event::SessionAgent;
use crate::process::Spawn;
use crate::{Host, Live, Workbench};

pub(crate) struct SessionPoll {
    #[cfg(feature = "grok")]
    grok: Option<super::grok::Session>,
}

impl SessionPoll {
    pub(crate) fn open(agent: SessionAgent, host: &dyn Host, spawn: &Spawn) -> Self {
        #[cfg(not(feature = "grok"))]
        let _ = (agent, host, spawn);
        Self {
            #[cfg(feature = "grok")]
            grok: (agent == SessionAgent::Grok && host.allows_live_plan_usage())
                .then(|| super::grok::Session::open(spawn)),
        }
    }

    pub(crate) async fn tick(&self, live: &Live) {
        #[cfg(feature = "grok")]
        if let Some(grok) = &self.grok {
            let due = grok.poll_at(live.protocol().as_ref());
            if let Some(due) = due {
                tokio::time::sleep_until(due).await;
                for out in grok.poll_plan(live.protocol().as_mut()) {
                    if let Out::Reply(line) = out {
                        live.send(line);
                    }
                }
                return;
            }
        }
        let _ = live;
        std::future::pending::<()>().await;
    }

    /// Remove billing replies from the turn stream. Return whether the line was turn activity.
    pub(crate) fn consume(&self, workbench: &Workbench, outs: &mut Vec<Out>) -> bool {
        #[cfg(feature = "grok")]
        {
            let activity = !matches!(outs.as_slice(), [Out::PlanReply(_)]);
            outs.retain_mut(|out| {
                if let Out::PlanReply(reply) = out {
                    if let (Some(grok), Some(reply)) = (&self.grok, reply.take()) {
                        grok.answered(workbench, reply);
                    }
                    false
                } else {
                    true
                }
            });
            activity
        }
        #[cfg(not(feature = "grok"))]
        {
            let _ = (workbench, outs);
            true
        }
    }
}
