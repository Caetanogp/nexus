//! Settings' MCP servers as the app last handed them to a server or a cloud machine (`host_mcp_servers`), saved in
//! the host's folder as `mcp-servers.json`. The host loads them at start, so a turn after a restart or a cloud wake
//! gets them before the app connects again. Each hand-over replaces the file whole.
//!
//! The file is readable by its owner only (0600), as `agent.env` is. Each server names its values by variable or
//! header (`secrets`), and the values sit under `values` by server and name: the host resolves each name there at
//! the agent's start ([`nexus_workbench::mcp_servers::configure_local`]). A file anyone else can read is refused
//! whole with one warning. Values are never logged: [`Handed`]'s `{:?}` shows their names only.
//!
//! The app's own background service never saves them: the app hands them in every hello, and its keychain keeps them.

use std::path::Path;

use nexus_workbench::mcp_servers::Handed;

/// The file's name in the host's folder.
pub const FILE: &str = "mcp-servers.json";

/// Replaces the saved servers with `handed`, readable by the owner only.
pub fn save(path: &Path, handed: &Handed) -> Result<(), String> {
    let bytes = serde_json::to_vec(handed).map_err(|error| format!("could not encode the MCP servers: {error}"))?;
    crate::provision::replace_file(path, &bytes, 0o600)
        .map_err(|error| format!("could not save the MCP servers at {}: {error}", path.display()))
}

/// The servers saved at `path`. None when there is no file, when others can read it, or when it is not a list of
/// servers; the last two print one warning that names no value.
pub fn load(path: &Path) -> Option<Handed> {
    let meta = std::fs::metadata(path).ok()?;
    if crate::files::permission_bits(&meta).is_some_and(|mode| mode & 0o077 != 0) {
        eprintln!(
            "nexus-host: {} can be read by others, so its MCP servers are not used. The app hands them again when it \
             connects.",
            path.display()
        );
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    match serde_json::from_slice::<Handed>(&bytes) {
        Ok(handed) => Some(handed),
        Err(_) => {
            eprintln!(
                "nexus-host: {} is not a list of MCP servers, so it is not used.",
                path.display()
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn handed() -> Handed {
        serde_json::from_value(json!({
            "servers": [{"name": "db", "command": "db-mcp", "secrets": ["DB_TOKEN"]}],
            "values": {"db": {"DB_TOKEN": "fake-db-token-value"}},
        }))
        .expect("a list")
    }

    #[test]
    fn a_saved_list_loads_back_and_only_its_owner_can_read_it() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join(FILE);
        assert_eq!(load(&path), None, "nothing saved yet");
        save(&path, &handed()).expect("saved");
        let mode = crate::files::permission_bits(&std::fs::metadata(&path).expect("file")).map(|mode| mode & 0o777);
        assert_eq!(mode, cfg!(unix).then_some(0o600));
        assert_eq!(load(&path), Some(handed()));
        // A hand-over replaces it whole.
        save(&path, &Handed::default()).expect("replaced");
        assert_eq!(load(&path), Some(Handed::default()));
    }

    #[test]
    fn a_file_others_can_read_or_a_broken_one_is_not_used() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join(FILE);
        save(&path, &handed()).expect("saved");
        // Windows has no mode that lets others read it.
        if cfg!(unix) {
            crate::files::chmod(&path, 0o644).expect("chmod");
            assert_eq!(load(&path), None);
        }
        std::fs::write(&path, "not json").expect("write");
        crate::files::chmod(&path, 0o600).expect("chmod");
        assert_eq!(load(&path), None);
    }

    #[test]
    fn a_hosts_tools_save_each_hand_over_and_start_from_the_saved_one() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join(FILE);
        let tools =
            crate::app_relay::AppTools::with_relay("nexus-host".into(), None).with_saved_servers(Some(path.clone()));
        assert!(!tools.opencode_allow_mcp_reads(), "nothing saved yet");
        let mut handed = handed();
        handed.opencode_allow_mcp_reads = true;
        tools.set_servers(handed.clone());
        assert_eq!(load(&path), Some(handed));
        // The next start (a restart, a wake) has them before the app connects.
        let restarted =
            crate::app_relay::AppTools::with_relay("nexus-host".into(), None).with_saved_servers(Some(path.clone()));
        assert!(restarted.opencode_allow_mcp_reads());
        // The app's own service saves nothing.
        let service = crate::app_relay::AppTools::with_relay("nexus-host".into(), None).with_saved_servers(None);
        service.set_servers(Handed::default());
        assert!(load(&path).is_some_and(|saved| saved.opencode_allow_mcp_reads));
    }

    #[test]
    fn the_debug_form_names_no_value() {
        let shown = format!("{:?}", handed());
        assert!(shown.contains("DB_TOKEN"));
        assert!(!shown.contains("fake-db-token-value"));
    }
}
