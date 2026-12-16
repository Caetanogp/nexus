//! Decode maps before duplicate keys can overwrite earlier definitions.

use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor},
};
use std::{collections::HashSet, fmt, marker::PhantomData};

#[derive(Deserialize)]
pub(super) struct Json {
    #[serde(rename = "mcpServers", deserialize_with = "unique")]
    pub servers: Vec<(String, Entry)>,
}

#[derive(Deserialize)]
pub(super) struct Toml {
    #[serde(rename = "mcp_servers", deserialize_with = "unique")]
    pub servers: Vec<(String, Entry)>,
}

#[derive(Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
pub(super) struct Entry {
    #[serde(rename = "type", default, deserialize_with = "present")]
    pub kind: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub command: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub url: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub args: Option<Vec<String>>,
    #[serde(default, deserialize_with = "names")]
    pub env: Option<Vec<String>>,
    #[serde(default, deserialize_with = "names")]
    pub headers: Option<Vec<String>>,
    #[serde(default, deserialize_with = "names")]
    pub http_headers: Option<Vec<String>>,
    #[serde(default, deserialize_with = "header_variables")]
    pub env_http_headers: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present")]
    pub bearer_token_env_var: Option<String>,
}

// Derived struct deserialization also accepts positional arrays. Require field names.
impl<'de> Deserialize<'de> for Entry {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Server;
        impl<'de> Visitor<'de> for Server {
            type Value = Entry;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a server object")
            }

            fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<Entry, M::Error> {
                Entry::deserialize(serde::de::value::MapAccessDeserializer::new(map))
            }
        }
        d.deserialize_map(Server)
    }
}

// Missing fields can select defaults. Explicit nulls cannot.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

fn header_variables<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    let entries = unique::<_, String>(d)?;
    if !entries.iter().all(|(_, var)| super::validate::variable(var)) {
        return Err(serde::de::Error::custom("invalid header variable"));
    }
    Ok(Some(entries.into_iter().map(|(name, _)| name).collect()))
}

fn names<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    let entries = unique::<_, String>(d)?;
    Ok(Some(entries.into_iter().map(|(name, _)| name).collect()))
}

fn unique<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Vec<(String, T)>, D::Error> {
    struct Entries<T>(PhantomData<T>);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for Entries<T> {
        type Value = Vec<(String, T)>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a map of unique names")
        }
        fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
            let mut entries = Vec::new();
            let mut seen = HashSet::new();
            while let Some(name) = map.next_key::<String>()? {
                if !seen.insert(name.clone()) {
                    return Err(serde::de::Error::custom("duplicate name"));
                }
                entries.push((name, map.next_value()?));
            }
            Ok(entries)
        }
    }
    d.deserialize_map(Entries(PhantomData))
}
