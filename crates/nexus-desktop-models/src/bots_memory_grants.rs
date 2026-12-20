//! A bot's grants on project memory, for its page's Overview: the projects whose shared notes the bot may read or
//! write (`GET /v1/bots/{id}/memory/grants`). Gateway lists only grants on live projects the person sees. Read-only
//! here: a project admin changes them on the project's page. A Gateway without the route (404 or 405) reads as `None`,
//! so the section stays away rather than failing.

use gpui_kit::Context;
use nexus_client::bots;
use nexus_client::project_memory::BotGrant;

use super::{Bots, BotsEvent, Call, Load};

impl Bots {
    /// Bot `id`'s grants on project memory ([`Bots::load_memory_grants`]). `Ready(None)`: Gateway keeps no grants.
    pub fn memory_grants(&self, id: &str) -> &Load<Option<Vec<BotGrant>>> {
        self.memory_grants.get(id).unwrap_or(&Load::Idle)
    }

    /// Read bot `id`'s grants on project memory. A refresh keeps what was read.
    pub fn load_memory_grants(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(request) = self
            .gateway
            .as_ref()
            .map(|gateway| gateway.read(bots::memory_grants(id)))
        else {
            return;
        };
        self.memory_grants.entry(id.into()).or_default().start();
        let key = id.to_string();
        self.call_detailed(Call::MemoryGrants(key.clone()), request, cx, move |this, answer, cx| {
            let grants = match answer {
                Ok(value) => Ok(Some(bots::read_memory_grants(&value))),
                Err(nexus_client::Error::Core(core)) if core.status == 404 || core.status == 405 => Ok(None),
                Err(error) => Err(error.to_string()),
            };
            this.memory_grants.entry(key.clone()).or_default().finish(grants);
            cx.emit(BotsEvent::MemoryGrants(key));
        });
        cx.notify();
    }
}
