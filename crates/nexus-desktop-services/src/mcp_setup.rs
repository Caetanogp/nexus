//! Settings operations for a reviewed, disabled MCP server proposal.

use nexus_desktop_core::{
    secrets::Vault,
    settings::{self, McpServer, Settings},
};
use nexus_desktop_mcp::mcp;
use nexus_workbench::app_actions::mcp::{Definition, Error, Revision};
use sha2::{Digest, Sha256};

pub fn read() -> Result<Settings, Error> {
    let file = crate::desktop_settings::file().ok_or(Error::Unavailable)?;
    settings::read_for_update(&file).map_err(|_| Error::Unavailable)
}

pub fn revision(settings: &Settings) -> Result<Revision, Error> {
    let bytes = serde_json::to_vec(&settings.mcp_servers).map_err(|_| Error::Unavailable)?;
    Ok(Revision::from(<[u8; 32]>::from(Sha256::digest(bytes))))
}

pub fn validate(settings: &Settings, definition: &Definition) -> Result<(), Error> {
    checked_server(settings, definition).map(drop)
}

fn checked_server(settings: &Settings, definition: &Definition) -> Result<McpServer, Error> {
    if settings
        .mcp_servers
        .iter()
        .any(|server| server.name.eq_ignore_ascii_case(&definition.name))
    {
        return Err(Error::Conflict);
    }
    let server = definition.disabled_server();
    mcp::check(std::slice::from_ref(&server)).map_err(|_| Error::Invalid)?;
    Ok(server)
}

/// The strict settings transaction covers checking the name and saved credential
/// ownership. Only the disabled definition is written.
pub fn save_disabled(
    definition: &Definition,
    recheck: impl FnOnce(&Settings) -> Result<(), Error>,
) -> Result<(), Error> {
    let file = crate::desktop_settings::file().ok_or(Error::Unavailable)?;
    save_disabled_at(
        &file,
        crate::desktop_settings::writable(),
        &crate::keychain::vault(),
        definition,
        recheck,
    )
}

fn save_disabled_at(
    file: &std::path::Path,
    owns: bool,
    vault: &Vault,
    definition: &Definition,
    recheck: impl FnOnce(&Settings) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut refusal = None;
    crate::desktop_settings::update_strict_at(file, owns, |settings| {
        append_disabled(settings, definition, vault, recheck).map_err(|error| {
            refusal = Some(error);
            "The reviewed MCP server was not saved.".into()
        })
    })
    .map_err(|_| refusal.unwrap_or(Error::Unavailable))?;
    Ok(())
}

fn append_disabled(
    settings: &mut Settings,
    definition: &Definition,
    vault: &Vault,
    recheck: impl FnOnce(&Settings) -> Result<(), Error>,
) -> Result<(), Error> {
    let server = checked_server(settings, definition)?;
    let (_, saved) = mcp::read_values_strict(vault).map_err(|_| Error::Unavailable)?;
    mcp::check_credential_claim(&settings.mcp_servers, &saved, &server.name).map_err(|_| Error::Conflict)?;
    recheck(settings)?;
    settings.mcp_servers.push(server);
    Ok(())
}

#[cfg(test)]
#[path = "mcp_setup_tests.rs"]
mod tests;
