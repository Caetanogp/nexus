use std::path::Path;

use nexus_agent_memory::{Sharing, Store};

use crate::driver;
use crate::event::SessionAgent;
use crate::harness::{Instructions, ToolNames, harness};
use crate::mcp_servers::{BUILTIN, SessionMcp};

#[derive(Clone, Copy, PartialEq)]
enum Channel {
    Inline,
    Metadata,
    File,
}

pub(crate) struct LaunchMemory<'a> {
    store: &'a Store,
    folder: &'a Path,
    sharing: Sharing,
    tools: Option<ToolNames>,
    claude: bool,
    channel: Channel,
}

impl<'a> LaunchMemory<'a> {
    pub(crate) fn new(
        instructions: Instructions,
        agent: SessionAgent,
        store: Option<&'a Store>,
        folder: &'a Path,
        sharing: Sharing,
    ) -> Option<Self> {
        crate::local_acp::require_builtin(agent).ok()?;
        let store = store?;
        let (channel, tools) = match instructions {
            Instructions::All { .. } => (
                Channel::Inline,
                harness(agent).app_tools().offered().then_some(ToolNames::Bare),
            ),
            Instructions::SessionTools(names) => (Channel::Metadata, Some(names)),
            Instructions::SessionFile(names) => (Channel::File, Some(names)),
            Instructions::OwnPrompt => return None,
        };
        Some(Self {
            store,
            folder,
            sharing,
            tools,
            claude: agent == SessionAgent::Claude,
            channel,
        })
    }

    fn render(&self) -> Option<String> {
        let text = match self.tools {
            Some(names) => self
                .store
                .launch_instructions(self.folder, self.sharing, BUILTIN, names, self.claude),
            None => self.store.instructions_for(self.folder, None, self.sharing),
        };
        match text {
            Ok(text) if !text.is_empty() => Some(text),
            Ok(_) => None,
            Err(error) => {
                eprintln!("nexus-workbench: could not load shared memory: {error}");
                None
            }
        }
    }

    pub(crate) fn before_launch(&self) -> Option<String> {
        (self.channel == Channel::Inline).then(|| self.render()).flatten()
    }

    pub(crate) fn after_launch(&self, mcp: &SessionMcp) -> Option<SessionPrompt> {
        if self.channel == Channel::Inline || !mcp.has_builtin_nexus() {
            return None;
        }
        Some(SessionPrompt {
            channel: self.channel,
            text: self.render()?,
        })
    }
}

pub(crate) struct SessionPrompt {
    channel: Channel,
    text: String,
}

impl SessionPrompt {
    pub(crate) fn into_metadata(self) -> Option<String> {
        (self.channel == Channel::Metadata).then_some(self.text)
    }

    #[cfg(feature = "opencode")]
    fn file(&self) -> Option<&str> {
        (self.channel == Channel::File).then_some(&self.text)
    }
}

pub(crate) fn inline_prompt(instructions: Instructions, memory: Option<&str>, after: Option<&str>) -> Option<String> {
    if !matches!(instructions, Instructions::All { .. }) {
        if after.is_some() {
            eprintln!("nexus-workbench: agent instruction channel does not take inline launch instructions");
        }
        return None;
    }
    if memory.is_none() && after.is_none() {
        return None;
    }
    let mut prompt = driver::instructions();
    append(&mut prompt, memory);
    append(&mut prompt, after);
    Some(prompt)
}

pub(crate) fn append(prompt: &mut String, text: Option<&str>) {
    if let Some(text) = text {
        prompt.push_str("\n\n");
        prompt.push_str(text);
    }
}

#[cfg(test)]
#[test]
fn custom_acp_cannot_attach_startup_memory_even_with_inline_instructions() {
    let dir = tempfile::tempdir().expect("memory fixture folder");
    let store = Store::new(dir.path().into());
    store.set_enabled(true).expect("enable synthetic memory");
    let instructions = Instructions::All { file: false };
    assert!(
        LaunchMemory::new(
            instructions,
            SessionAgent::Acp,
            Some(&store),
            dir.path(),
            Sharing::Shared
        )
        .is_none()
    );
    assert!(
        LaunchMemory::new(
            instructions,
            SessionAgent::Claude,
            Some(&store),
            dir.path(),
            Sharing::Shared
        )
        .is_some()
    );
}

#[cfg(feature = "opencode")]
pub(crate) fn opencode_files(
    env: &mut std::collections::HashMap<String, String>,
    mcp: &SessionMcp,
    config: &crate::Config,
    memory: Option<&SessionPrompt>,
) {
    use crate::harness::opencode;

    let dir = config
        .instructions
        .clone()
        .unwrap_or_else(|| std::env::temp_dir().join("nexus-workbench"));
    let text = opencode::instructions_text(mcp);
    match driver::instructions_file_with_text(&dir, &text) {
        Ok(file) => opencode::with_instructions(env, &file),
        Err(error) => eprintln!(
            "nexus-workbench: could not write the agent instructions in {}: {error}",
            dir.display()
        ),
    }
    if let (Some(text), Some(store)) = (memory.and_then(SessionPrompt::file), &config.memory) {
        match store.prompt_file(text) {
            Ok(file) => opencode::with_instructions(env, &file),
            Err(error) => eprintln!("nexus-workbench: could not write shared memory instructions: {error}"),
        }
    }
}

mod grok;
pub(crate) use grok::record_open as record_grok_open;

impl crate::Workbench {
    pub(crate) fn attach_startup_memory(
        &self,
        live: &crate::Live,
        record: &crate::store::ThreadRecord,
        resume: bool,
        memory: Option<SessionPrompt>,
    ) {
        use crate::acp::StartupInstructions;

        let metadata = memory.and_then(SessionPrompt::into_metadata);
        let startup = if grok::keeps_startup_rules(record.summary.agent) {
            grok::prepare(self, live, record, resume, metadata)
        } else {
            metadata.map_or(StartupInstructions::None, StartupInstructions::Memory)
        };
        live.protocol().startup_instructions(startup);
    }
}
