//! The person's other computers, as this one reaches them: their signed records, the device link's target and
//! read-only synced history. Requests and commands go over the device link (`computer/controller.rs`).
use super::*;
use crate::computer::ClientTransport;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Presence {
    version: u8,
    scope: c::Scope,
    computer_id: String,
    runner_device_id: String,
    name: String,
    generation: i64,
    issued_at: i64,
    expires_at: i64,
    enabled: bool,
    capabilities: Vec<String>,
    signature: String,
}
impl Presence {
    fn message(&self) -> String {
        let mut caps = self.capabilities.clone();
        caps.sort();
        message(
            "nexus-computer-presence-v1",
            &self.scope,
            &[
                self.computer_id.clone(),
                self.runner_device_id.clone(),
                self.name.clone(),
                self.generation.to_string(),
                self.issued_at.to_string(),
                self.expires_at.to_string(),
                self.enabled.to_string(),
                caps.join(","),
            ],
        )
    }
}
impl GatewayBackend {
    async fn computer_presences(&self, trusted: &Trusted) -> Result<Vec<(Presence, Value)>> {
        let listed = self
            .client
            .get(nexus_client::computers::LIST)
            .await
            .map_err(|e| refusal(&e))?;
        let mut result = Vec::new();
        for value in listed["computers"].as_array().ok_or(INVALID)?.iter().take(128) {
            let Ok(p) = serde_json::from_value::<Presence>(value.clone()) else {
                continue;
            };
            if p.version != 1
                || p.scope != self.computer_scope
                || thread_path(&p.computer_id).is_err()
                || p.generation < 1
                || p.generation > 9_007_199_254_740_991
                || p.issued_at < 0
                || p.issued_at > crate::now_ms() + 5_000
                || p.expires_at
                    .checked_sub(p.issued_at)
                    .is_none_or(|ttl| ttl <= 0 || ttl > 45_000)
                || p.name.len() > 160
                || p.name.chars().count() > 64
                || p.name.chars().any(char::is_control)
                || !known_capabilities(&p.capabilities)
            {
                continue;
            }
            let Some(signing) = trusted
                .holders
                .iter()
                .find(|h| h.id == p.runner_device_id)
                .and_then(|h| h.keys.signing)
            else {
                continue;
            };
            if !raw(&p.signature).is_ok_and(|sig| e2e::verify(&signing, &p.message(), &sig)) {
                continue;
            }
            result.push((p, value.clone()));
        }
        Ok(result)
    }
    /// The computers with a live device-link host connection (`GET /v1/computers/connected`). Empty when Gateway does
    /// not serve the route.
    async fn connected(&self) -> Result<std::collections::HashSet<String>> {
        let listed = match self.client.get(CONNECTED).await {
            Ok(listed) => listed,
            Err(error) if not_found(&error) => return Ok(Default::default()),
            Err(error) => return Err(refusal(&error)),
        };
        Ok(connected_ids(&listed))
    }
}
const CONNECTED: &str = "/v1/computers/connected";

/// The computer ids in `GET /v1/computers/connected`'s answer: `{"computers":[{"computerId":"…","since":"…"}]}`.
fn connected_ids(listed: &Value) -> std::collections::HashSet<String> {
    listed["computers"]
        .as_array()
        .into_iter()
        .flatten()
        .take(128)
        .filter_map(|row| row["computerId"].as_str())
        .filter(|id| thread_path(id).is_ok())
        .map(String::from)
        .collect()
}

/// Whether a presence lists only capabilities a runner signs ([`CAPABILITIES`]), each once.
fn known_capabilities(capabilities: &[String]) -> bool {
    capabilities.len() <= CAPABILITIES.len()
        && capabilities
            .iter()
            .enumerate()
            .all(|(i, c)| CAPABILITIES.contains(&c.as_str()) && !capabilities[..i].contains(c))
}
impl ClientTransport for GatewayBackend {
    fn computers(&self) -> BoxFuture<'_, Result<Value>> {
        Box::pin(async move {
            let trusted = self.directory().await?;
            // A computer on the device link no longer renews its presence: `linked` says it is online.
            let connected = self.connected().await.unwrap_or_default();
            let computers = self
                .computer_presences(&trusted)
                .await?
                .into_iter()
                .map(|(p, mut v)| {
                    v["linked"] = json!(connected.contains(&p.computer_id));
                    v
                })
                .collect::<Vec<_>>();
            Ok(json!({"computers":computers,"serverTime":crate::now_ms()}))
        })
    }
    fn link_target(&self, computer: String) -> BoxFuture<'_, Result<Option<c::LinkTarget>>> {
        Box::pin(async move {
            thread_path(&computer)?;
            if !self.connected().await?.contains(&computer) {
                return Ok(None);
            }
            let trusted = self.directory().await?;
            let Some((p, _)) = self
                .computer_presences(&trusted)
                .await?
                .into_iter()
                .find(|(p, _)| p.computer_id == computer)
            else {
                return Ok(None);
            };
            let runner_key = trusted
                .holders
                .iter()
                .find(|h| h.id == p.runner_device_id)
                .and_then(|h| h.keys.signing)
                .ok_or(INVALID)?;
            Ok(Some(c::LinkTarget {
                scope: self.computer_scope.clone(),
                me: trusted.me.id.clone(),
                runner_device_id: p.runner_device_id,
                runner_key,
            }))
        })
    }
    fn remove_from_list(&self, computer: String) -> BoxFuture<'_, Result<c::ListRemoval>> {
        Box::pin(async move {
            thread_path(&computer)?;
            match self.client.delete(&format!("/v1/computers/{computer}")).await {
                Ok(_) => Ok(c::ListRemoval::Removed),
                Err(error) => match &error {
                    nexus_client::Error::Core(core) => {
                        c::ListRemoval::from_refusal(core.status, core.code.as_deref()).ok_or_else(|| refusal(&error))
                    }
                    _ => Err(refusal(&error)),
                },
            }
        })
    }
    fn synced_page(
        &self,
        thread: String,
        before: Option<i64>,
        after: Option<i64>,
        limit: usize,
    ) -> BoxFuture<'_, Result<Value>> {
        Box::pin(async move {
            thread_path(&thread)?;
            if before.is_some() && after.is_some() || before.is_some_and(|n| n < 0) || after.is_some_and(|n| n < -1) {
                return Err(INVALID.into());
            }
            let trusted = self.directory().await?;
            let header = self
                .client
                .get(&format!("/v1/threads/{thread}"))
                .await
                .map_err(|e| refusal(&e))?;
            if header["threadId"] != thread {
                return Err(INVALID.into());
            }
            let query = if let Some(n) = before {
                format!("before={n}")
            } else if let Some(n) = after {
                format!("after={n}")
            } else if let Some(n) = header["lastSeq"].as_i64().and_then(|n| n.checked_add(1)) {
                format!("before={n}")
            } else {
                "after=-1".into()
            };
            let page = self
                .client
                .get(&format!(
                    "/v1/threads/{thread}/events?{query}&limit={}",
                    limit.clamp(1, 100)
                ))
                .await
                .map_err(|e| refusal(&e))?;
            let mut keys = std::collections::HashMap::<i32, e2e::ContentKey>::new();
            let mut events = Vec::new();
            for event in page["events"].as_array().ok_or(INVALID)?.iter().take(100) {
                let Some(seq) = event["seq"].as_u64() else { continue };
                let at = event["at"].as_i64().unwrap_or(0);
                let mut opened = json!({"state":"unreadable","seq":seq,"at":at});
                if event["sealed"].is_null() {
                    opened["state"] = json!("local");
                    events.push(opened);
                    continue;
                }
                if let Some(version) = event["keyVersion"]
                    .as_i64()
                    .and_then(|n| i32::try_from(n).ok())
                    .filter(|n| *n > 0)
                {
                    if let std::collections::hash_map::Entry::Vacant(slot) = keys.entry(version) {
                        match self
                            .client
                            .get(&format!(
                                "/v1/threads/{thread}/keys?device={}&version={version}",
                                trusted.me.id
                            ))
                            .await
                        {
                            // A teammate's thread, or one locked to the team key: its team copy.
                            Err(error) if not_found(&error) => match self
                                .team_content_key(
                                    &thread,
                                    version,
                                    header["personId"].as_str().unwrap_or_default(),
                                    &trusted,
                                )
                                .await?
                            {
                                Some(key) => {
                                    slot.insert(key);
                                }
                                None => opened["state"] = json!("no-key"),
                            },
                            Err(error) => return Err(refusal(&error)),
                            Ok(copy) => {
                                let result = (|| {
                                    if copy["threadId"] != thread
                                        || copy["deviceId"] != trusted.me.id
                                        || copy["keyVersion"] != version
                                    {
                                        return Err(INVALID.to_string());
                                    }
                                    let sender = val(&copy, "senderDeviceId")?;
                                    let signer = trusted
                                        .holders
                                        .iter()
                                        .find(|h| h.id == sender)
                                        .and_then(|h| h.keys.signing)
                                        .ok_or(INVALID)?;
                                    let locked = raw(&val(&copy, "lockedKey")?)?;
                                    let epoch = e2e::epoch_of(version).ok_or(INVALID)?;
                                    if !e2e::verify(
                                        &signer,
                                        &e2e::thread_key_message(&thread, epoch, &trusted.me.id, &locked)
                                            .map_err(|_| INVALID)?,
                                        &raw(&val(&copy, "signature")?)?,
                                    ) {
                                        return Err(INVALID.into());
                                    }
                                    self.device
                                        .unlock_content_key(&thread, epoch, &trusted.me.id, &locked)
                                        .map_err(|_| INVALID.into())
                                })();
                                if let Ok(key) = result {
                                    slot.insert(key);
                                }
                            }
                        }
                    }
                    if let Some(key) = keys.get(&version) {
                        let plain = (|| {
                            let bytes = key
                                .open_event(&thread, seq, &raw(&val(event, "sealed")?)?)
                                .map_err(|_| INVALID)?;
                            if bytes.len() > 256 * 1024 {
                                return Err(INVALID.to_string());
                            }
                            serde_json::from_slice::<Value>(&bytes).map_err(|_| INVALID.into())
                        })();
                        if let Ok(p) = plain
                            && p["version"] == 1
                            && let Some(text) = p["event_json"].as_str()
                            && let Ok(body) = serde_json::from_str::<Value>(text)
                            && body["kind"].is_string()
                        {
                            let h = &p["thread"];
                            let origin = h
                                .get("origin")
                                .and_then(|v| serde_json::from_value::<c::Origin>(v.clone()).ok())
                                .unwrap_or(c::Origin::Unknown);
                            opened = json!({"state":"open","seq":seq,"at":p["at"],"thread":{"localId":h["local_id"],"title":h["title"],"projectName":h["project_name"],"projectPath":h["project_path"],"origin":origin},"event":body});
                        }
                    }
                }
                events.push(opened);
            }
            Ok(json!({"thread":header,"events":events,"more":page["more"].as_bool().unwrap_or(false)}))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps(list: &[&str]) -> Vec<String> {
        list.iter().map(|c| c.to_string()).collect()
    }

    #[test]
    fn a_sender_accepts_every_capability_a_runner_signs() {
        assert!(known_capabilities(&caps(&CAPABILITIES)));
        assert!(known_capabilities(&caps(&["projects", "start", "settings"])));
        assert!(!known_capabilities(&caps(&["projects", "projects"])));
        assert!(!known_capabilities(&caps(&["projects", "shell"])));
    }
}
