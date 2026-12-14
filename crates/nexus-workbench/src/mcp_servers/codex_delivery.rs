//! Codex needs separate credentials for the launcher and the app's own tools.

use super::*;

pub(super) fn prepare(
    program: &str,
    servers: &[McpServer],
    values: &Values,
    app: AppServers,
    grant: impl FnOnce(crate::app_socket::Launchables) -> Option<(String, String)>,
) -> LauncherLaunch {
    // The caller records which built-ins it added after checking for Settings overrides.
    let needs_grant = |server: &McpServer| {
        server.command.is_some() && !(app.nexus && server.name == BUILTIN) && !(app.browser && server.name == BROWSER)
    };
    let local: Vec<_> = enabled(servers)
        .map(|(_, server)| server)
        .filter(|server| needs_grant(server))
        .cloned()
        .collect();
    let mut launchable = session_servers(&local, values).launchable;
    for server in launchable.values_mut() {
        server.inherited = InheritedEnv::NoCredentialsOrFence;
    }
    let credential = if program.is_empty() || launchable.is_empty() {
        None
    } else {
        grant(launchable)
    };

    let mut left_out = Vec::new();
    let mut entries = Vec::new();
    let mut direct = Values::new();
    for (_, server) in enabled(servers) {
        if !needs_grant(server) {
            if let Some(own) = values.get(&server.name) {
                direct.insert(server.name.clone(), own.clone());
            }
            entries.push(server.clone());
        } else if credential.is_some() {
            let mut entry = server.clone();
            entry.command = Some(program.into());
            entry.args = vec![launch_arg(&server.name)];
            entry.secrets = vec![LAUNCH_ADDRESS_VAR.into(), LAUNCH_TOKEN_VAR.into()];
            if codex_memory::is_nexus_server(server) {
                entry.secrets.push(nexus_agent_memory::tools::SHARING_ENV.into());
            }
            entry.plugin = None;
            entries.push(entry);
        } else {
            left_out.push(server.name.clone());
        }
    }
    let (args, mut env) = launch(SessionAgent::Codex, &entries, &direct);
    if let Some((address, token)) = credential {
        env.push((LAUNCH_ADDRESS_VAR.into(), address));
        env.push((LAUNCH_TOKEN_VAR.into(), token));
    }
    LauncherLaunch { args, env, left_out }
}
