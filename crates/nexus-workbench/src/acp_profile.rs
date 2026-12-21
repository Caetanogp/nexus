//! Local ACP profiles. Only the portable request crosses the import boundary.
//! Review arguments and local values for credentials. Nexus cannot detect every secret.
//! Tool grants limit Nexus tools only. Agents retain their own tools, memory and network access.

mod policy;
mod registry;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod registry_files;
pub mod setup;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use registry::RunApproval;
pub use registry::{ApprovedProfile, Profiles, Review};

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[cfg(all(unix, any(test, feature = "local-acp-test-support")))]
pub(crate) fn test_registry_directory() -> std::io::Result<tempfile::TempDir> {
    use std::os::unix::fs::PermissionsExt;
    tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in(std::env::temp_dir().canonicalize()?)
}

/// Show this before collecting arguments and approving a profile.
pub const REVIEW_WARNING: &str = "Keep credentials out of arguments and environment values. The agent can use its own tools, network, credentials and memory. Replacing the executable at the same path keeps approval.";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolGroup {
    Subsessions,
    Memory,
    Terminal,
    App,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Request {
    version: u32,
    name: String,
    protocol: String,
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: Vec<String>,
    #[serde(default, deserialize_with = "tool_object")]
    nexus_tools: ToolRequest,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ToolRequest {
    enabled: bool,
    #[serde(default, deserialize_with = "tool_names")]
    groups: Vec<ToolGroup>,
}

impl ToolRequest {
    fn effective(&self) -> BTreeSet<ToolGroup> {
        let Self { enabled, groups } = self;
        if *enabled {
            groups.iter().copied().collect()
        } else {
            BTreeSet::new()
        }
    }
}

// Serde also accepts structs as positional arrays. Require named fields for permissions.
fn tool_object<'de, D: serde::Deserializer<'de>>(input: D) -> Result<ToolRequest, D::Error> {
    struct Object;
    impl<'de> serde::de::Visitor<'de> for Object {
        type Value = ToolRequest;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a nexusTools object")
        }
        fn visit_map<M: serde::de::MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
            ToolRequest::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }
    input.deserialize_map(Object)
}

// JSON also represents unit variants as objects. Accept only literal group names.
fn tool_names<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Vec<ToolGroup>, D::Error> {
    use serde::de::IntoDeserializer;
    Vec::<String>::deserialize(input)?
        .into_iter()
        .map(|name| ToolGroup::deserialize(name.into_deserializer()))
        .collect()
}

/// A portable request carries neither a local identity nor any approval.
#[derive(Clone)]
pub struct Profile(Request);

const MAX_PROFILE_JSON: usize = 64 * 1024;

impl Profile {
    pub fn parse(json: &str) -> Result<Self, String> {
        if json.len() > MAX_PROFILE_JSON {
            return Err("Limit profile JSON to 64 KiB.".into());
        }
        if !json.trim_start().starts_with('{') {
            return Err("Supply a JSON profile object.".into());
        }
        let request: Request = serde_json::from_str(json).map_err(|error| {
            // Serde diagnostics can include an entire argument or environment value.
            let message = error.to_string();
            for kind in ["unknown field", "duplicate field", "missing field"] {
                if message.starts_with(kind) {
                    let field = message
                        .split('`')
                        .nth(1)
                        .filter(|key| key.len() <= 48 && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
                        .unwrap_or("");
                    return format!("{kind} {field} at line {}, column {}", error.line(), error.column());
                }
            }
            if message.starts_with("unknown variant") {
                return "Unknown nexusTools group.".into();
            }
            format!(
                "Invalid profile field at line {}, column {}",
                error.line(),
                error.column()
            )
        })?;
        let Request {
            version,
            name,
            protocol,
            command,
            args,
            env,
            nexus_tools,
        } = &request;
        if *version != 1 {
            return Err("Unsupported version. Use version 1.".into());
        }
        if protocol != "acp" {
            return Err("Unsupported protocol. Use acp.".into());
        }
        if name.trim().is_empty() || name.chars().count() > 128 || name.contains(policy::hidden) {
            return Err("Enter a name with 1 to 128 characters and no control or direction marks.".into());
        }
        policy::command(Path::new(command))?;
        if args.iter().any(|arg| !policy::literal(arg)) {
            return Err("Use literal args without shell expressions.".into());
        }
        let mut keys = BTreeSet::new();
        for key in env {
            if !policy::environment(key) || !keys.insert(key.to_ascii_uppercase()) {
                return Err("Use distinct, non-injecting env names.".into());
            }
        }
        if nexus_tools.groups.iter().collect::<BTreeSet<_>>().len() != nexus_tools.groups.len() {
            return Err("Remove duplicate nexusTools groups.".into());
        }
        Ok(Self(request))
    }

    pub fn portable_json(&self) -> String {
        serde_json::to_string(&self.0).expect("profile contains only JSON values")
    }

    fn persisted_json(&self) -> Result<String, &'static str> {
        let json = self.portable_json();
        if json.len() > MAX_PROFILE_JSON {
            return Err("Limit the saved profile JSON to 64 KiB.");
        }
        Ok(json)
    }

    pub fn name(&self) -> &str {
        &self.0.name
    }
    pub fn environment_names(&self) -> &[String] {
        &self.0.env
    }

    fn declaration(&self, environment: BTreeMap<String, String>) -> Result<Declaration, &'static str> {
        let Request {
            version: _,
            name: _,
            protocol: _,
            command,
            args,
            env: _,
            nexus_tools,
        } = &self.0;
        Ok(Declaration {
            command: command.clone(),
            resolved: policy::resolve(Path::new(command))?,
            args: args.clone(),
            environment,
            tools_enabled: nexus_tools.enabled,
            tools: nexus_tools.effective(),
        })
    }
}

/// The prefix keeps local identities separate from catalog and built-in session ids.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct ProfileId(Uuid);

impl ProfileId {
    pub fn generate() -> Self {
        Self(Uuid::new_v4())
    }

    pub fn parse(value: &str) -> Option<Self> {
        let id = Self(Uuid::parse_str(value.strip_prefix("local-")?).ok()?);
        (id.0.get_variant() == uuid::Variant::RFC4122 && id.0.get_version_num() == 4 && id.to_string() == value)
            .then_some(id)
    }
}

impl std::fmt::Display for ProfileId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "local-{}", self.0)
    }
}

/// Supply both identifiers from trusted local storage, outside the portable profile.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct LocalScope {
    pub installation: Uuid,
    pub user: Uuid,
}

/// Review shows the same declaration that launch checks. Never log or serialize local values.
#[derive(PartialEq, Eq)]
pub struct Declaration {
    pub command: String,
    pub resolved: PathBuf,
    pub args: Vec<String>,
    pub environment: BTreeMap<String, String>,
    pub tools_enabled: bool,
    pub tools: BTreeSet<ToolGroup>,
}

pub struct LocalProfile {
    profile: Profile,
    values: BTreeMap<String, String>,
}

impl LocalProfile {
    pub fn new(profile: Profile, values: BTreeMap<String, String>) -> Result<Self, &'static str> {
        let local = Self { profile, values };
        local.check_values()?;
        Ok(local)
    }

    fn check_values(&self) -> Result<(), &'static str> {
        let names = self.profile.environment_names();
        let values = &self.values;
        if values.values().map(String::len).sum::<usize>() > 64 * 1024 {
            return Err("Limit local environment values to 64 KiB.");
        }
        if names.len() != values.len() || names.iter().any(|key| values.get(key).is_none_or(|s| s.contains('\0'))) {
            return Err("Supply exactly the requested env values locally.");
        }
        Ok(())
    }

    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    fn declaration(&self) -> Result<Declaration, &'static str> {
        self.check_values()?;
        self.profile.declaration(self.values.clone())
    }
}

#[cfg(test)]
mod tests;
