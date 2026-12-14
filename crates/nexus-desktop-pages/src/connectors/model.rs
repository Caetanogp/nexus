use super::*;
use nexus_client::connectors as wire;

// ------------------------------------------------------------------ What Gateway sends

/// What the reader may do, from `GET /v1/tenants/me`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Rights {
    /// `policy.manage`: an owner or admin.
    pub(super) manage: bool,
    /// `connections.manage_own`: may connect their own accounts.
    pub(super) own: bool,
}

pub(super) fn parse_rights(me: &Value) -> Rights {
    let has = |name: &str| list(me, "permissions").iter().any(|item| item.as_str() == Some(name));
    Rights {
        manage: has("policy.manage"),
        own: has("connections.manage_own"),
    }
}

/// Whether a member may connect (`memberAccess`): absent is yes, `null` is unknown, `false` is no.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Access {
    Usable,
    Unavailable,
    Unknown,
}

/// One input of a key connector's form (`formFields`).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Field {
    pub(super) name: String,
    pub(super) label: String,
    pub(super) description: Option<String>,
    pub(super) placeholder: Option<String>,
    pub(super) required: bool,
    pub(super) secret: bool,
}

/// One connector of `GET /v1/connectors`.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Connector {
    pub(super) name: String,
    pub(super) description: String,
    pub(super) operations: Vec<(String, String)>,
    /// Absent reads as offered: an older Gateway offered every one.
    pub(super) offered: bool,
    pub(super) usable: Access,
    /// `user` and `org`: whose accounts it runs with. Empty when it has its own setup.
    pub(super) connects: Vec<String>,
    /// It connects with a key form.
    pub(super) keyed: bool,
    pub(super) fields: Vec<Field>,
    pub(super) oauth: bool,
}

/// One account of `GET /v1/connections`. The secret never comes back.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Connection {
    pub(super) connector: String,
    /// `user` or `org`.
    pub(super) scope: String,
    pub(super) account: String,
    pub(super) name: String,
    pub(super) identity: Option<String>,
    pub(super) needs_reconnect: bool,
    pub(super) suspended: bool,
    pub(super) last4: Option<String>,
    pub(super) created_at: String,
}

/// Who may use a connector, from `GET /v1/policies/connectors` (owners and admins only).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Availability {
    pub(super) name: String,
    /// `disabled`, `available` or `enabled_for_all`.
    pub(super) level: String,
    /// Team slugs. Empty means the whole organization.
    pub(super) teams: Vec<String>,
    /// Nobody chose yet.
    pub(super) default: bool,
}

pub(super) fn string(value: &Value, key: &str) -> Option<String> {
    text(value.get(key).and_then(Value::as_str).map(String::from))
}

/// Gateway's text, trimmed. Blank reads as absent.
fn text(value: Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(String::from)
}

pub(super) fn list<'a>(answer: &'a Value, key: &str) -> &'a [Value] {
    answer
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

pub(super) fn parse_fields(form: &wire::Form) -> Vec<Field> {
    form.properties
        .iter()
        .map(|(name, property)| {
            let spaced = name.replace('_', " ");
            let mut chars = spaced.chars();
            let label = chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or_default();
            Field {
                name: name.clone(),
                label,
                description: text(property.description.clone()),
                placeholder: property.example.clone(),
                required: form.required.iter().any(|item| item == name),
                secret: property.secret == Some(true),
            }
        })
        .collect()
}

pub(super) fn parse_connectors(answer: &Value) -> Vec<Connector> {
    wire::read::<wire::Catalog>(answer)
        .connectors
        .into_iter()
        .filter_map(|item| {
            let name = text(item.name)?;
            Some(Connector {
                name,
                description: text(item.description).unwrap_or_default(),
                operations: item
                    .operations
                    .into_iter()
                    .filter_map(|operation| Some((text(operation.name)?, text(operation.summary).unwrap_or_default())))
                    .collect(),
                offered: item.offered != Some(false),
                usable: match item.usable {
                    wire::MemberAccess::Usable => Access::Usable,
                    wire::MemberAccess::Unavailable => Access::Unavailable,
                    wire::MemberAccess::Unknown => Access::Unknown,
                },
                connects: item.connects,
                keyed: item.form.is_some(),
                fields: item.form.as_ref().map(parse_fields).unwrap_or_default(),
                oauth: item.oauth == Some(true),
            })
        })
        .collect()
}

pub(super) fn parse_connection(item: wire::Connection) -> Option<Connection> {
    let account = text(item.account)?;
    Some(Connection {
        connector: text(item.connector)?,
        scope: if text(item.scope).as_deref() == Some("org") {
            "org".into()
        } else {
            "user".into()
        },
        name: text(item.name).unwrap_or_else(|| account.clone()),
        account,
        identity: text(item.identity),
        needs_reconnect: text(item.status).as_deref() == Some("needs_reconnect"),
        suspended: item.suspended == Some(true),
        last4: text(item.last4),
        created_at: text(item.created_at).unwrap_or_default(),
    })
}

pub(super) fn parse_connections(answer: &Value) -> Vec<Connection> {
    wire::read::<wire::Connections>(answer)
        .connections
        .into_iter()
        .filter_map(parse_connection)
        .collect()
}

/// The account name in a disconnect's answer.
pub(super) fn parse_disconnected(answer: &Value) -> Option<String> {
    text(wire::read::<wire::Disconnected>(answer).disconnected?.name)
}

fn availability_item(item: wire::Availability) -> Option<Availability> {
    let level = text(item.availability)?;
    if !matches!(level.as_str(), "disabled" | "available" | "enabled_for_all") {
        return None;
    }
    Some(Availability {
        name: text(item.name)?,
        level,
        teams: item.teams,
        default: item.default == Some(true),
    })
}

pub(super) fn parse_one_availability(answer: &Value) -> Option<Availability> {
    availability_item(wire::read(answer))
}

pub(super) fn parse_availability(answer: &Value) -> Vec<Availability> {
    wire::read::<wire::Availabilities>(answer)
        .connectors
        .into_iter()
        .filter_map(availability_item)
        .collect()
}

/// One thing a connector lets agents do, from `GET /v1/connectors/{name}`: the list omits each operation's effect.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Ability {
    /// It changes something at the service (`effect: mutate`).
    pub(super) changes: bool,
    pub(super) text: String,
}

pub(super) fn parse_abilities(answer: &Value) -> Vec<Ability> {
    wire::read::<wire::Detail>(answer)
        .operations
        .into_iter()
        .filter_map(|operation| {
            let name = text(operation.name)?;
            Some(Ability {
                changes: text(operation.effect).as_deref() == Some("mutate"),
                text: text(operation.summary)
                    .map(|summary| plain_summary(&summary))
                    .unwrap_or_else(|| name.replace('_', " ")),
            })
        })
        .collect()
}

/// An operation's summary without the catalogue's lead-in: "Write (needs a write grant): resolve a thread" reads
/// "Resolve a thread", because the Change heading over it already says so.
pub(super) fn plain_summary(summary: &str) -> String {
    let text = summary.trim();
    let text = match text.strip_prefix("Write") {
        Some(rest) => rest
            .split_once("): ")
            .or_else(|| rest.split_once(": "))
            .map_or(text, |(_, rest)| rest),
        None => text,
    };
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// Chat's master switch, from `GET /v1/policies/chat-writes`.
pub(super) fn parse_chat(answer: &Value) -> Option<bool> {
    wire::read::<wire::ChatWrites>(answer).enabled
}
