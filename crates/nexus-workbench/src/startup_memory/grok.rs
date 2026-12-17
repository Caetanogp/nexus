use crate::{Live, Workbench, acp::StartupInstructions, event::SessionAgent, store::ThreadRecord};

pub(super) fn keeps_startup_rules(agent: SessionAgent) -> bool {
    match agent {
        #[cfg(feature = "grok")]
        SessionAgent::Grok => true,
        #[cfg(feature = "opencode")]
        SessionAgent::Opencode => false,
        SessionAgent::Claude
        | SessionAgent::Codex
        | SessionAgent::Nexus
        | SessionAgent::Antigravity
        | SessionAgent::Acp => false,
    }
}

pub(super) fn prepare(
    workbench: &Workbench,
    live: &Live,
    record: &ThreadRecord,
    resume: bool,
    instructions: Option<String>,
) -> StartupInstructions {
    if !resume {
        live.state().grok_memory_rules = Some(instructions.is_some());
        return instructions.map_or(StartupInstructions::None, StartupInstructions::Memory);
    }
    if instructions.is_some() {
        return StartupInstructions::None;
    }
    match workbench
        .store()
        .has_grok_memory_rules(&record.summary.id, &record.native_id)
    {
        Ok(true) => StartupInstructions::IgnoreEarlierMemory,
        Ok(false) => StartupInstructions::None,
        Err(error) => {
            eprintln!("nexus-workbench: could not read Grok startup memory state: {error}");
            StartupInstructions::None
        }
    }
}

pub(crate) fn record_open(workbench: &Workbench, thread: &str, native: &str, live: &Live) {
    let Some(sent) = live.state().grok_memory_rules.take() else {
        return;
    };
    if let Err(error) = workbench.store().save_grok_memory_rules(thread, native, sent) {
        eprintln!("nexus-workbench: could not save Grok startup memory state: {error}");
    }
}
