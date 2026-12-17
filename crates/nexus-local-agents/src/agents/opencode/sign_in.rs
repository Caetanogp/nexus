use serde_json::Value;

/// A stored connection verifies the configured provider. Environment and config keys may be absent from this list.
pub(super) fn stored_sign_in(stdout: &str) -> Option<String> {
    // OpenCode can print banners before the JSON, including lines that start with a bracket.
    let integrations = std::iter::successors(Some(stdout), |rest| rest.split_once('\n').map(|(_, next)| next))
        .map(str::trim_start)
        .filter(|rest| rest.starts_with('['))
        .find_map(|rest| {
            serde_json::Deserializer::from_str(rest)
                .into_iter::<Vec<Value>>()
                .next()?
                .ok()
        })?;
    let (integration, connection) = integrations.iter().find_map(|integration| {
        let connection = integration
            .get("connections")?
            .as_array()?
            .iter()
            .find(|connection| active_connection(connection))?;
        Some((integration, connection))
    })?;
    let name = display_field(integration, "name")
        .or_else(|| display_field(integration, "id"))
        .unwrap_or(nexus_agents::Agent::Opencode.entry().identity.name);
    Some(match display_field(connection, "label") {
        Some(label) => format!("{name} ({label})"),
        None => name.to_owned(),
    })
}

fn active_connection(connection: &Value) -> bool {
    let has_identity = ["type", "method"]
        .iter()
        .any(|field| display_field(connection, field).is_some());
    let inactive = ["status", "state"]
        .iter()
        .filter_map(|field| display_field(connection, field))
        .any(|status| {
            ["expired", "failed", "invalid", "revoked"]
                .iter()
                .any(|inactive| status.eq_ignore_ascii_case(inactive))
        });
    has_identity && !inactive
}

fn display_field<'a>(entry: &'a Value, key: &str) -> Option<&'a str> {
    entry
        .get(key)?
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}
