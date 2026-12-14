use std::{io, path::Path};

use crate::{STARTUP_LIMIT, Sharing, Store, tools};

impl Store {
    /// Startup instructions for a session with memory tools. The index uses the same recall name as the guidance.
    pub fn launch_instructions(
        &self,
        cwd: &Path,
        sharing: Sharing,
        server: &str,
        names: tools::ToolNames,
        claude: bool,
    ) -> io::Result<String> {
        let guidance = self.launch_guidance_with_names(server, names, claude);
        let recall = names.tool(server, "recall");
        self.render_startup_with_recall(cwd, Some(&guidance), STARTUP_LIMIT, Some(sharing), Some(&recall))
    }
}
