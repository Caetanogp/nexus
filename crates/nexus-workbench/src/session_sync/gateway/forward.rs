//! Forwarding (README, Forwarding): this device's own copies of other devices' thread keys in Gateway, sealed again for
//! the person's trusted devices that lack them, and added to an approval. Only a copy that a device this one
//! trusts signed is forwarded, and only to devices this one trusts, both checked again right before each seal, against
//! the directory and the revocations this device remembers (`trust.rs`). Nothing here makes or rotates a key.

use std::collections::{HashMap, HashSet};

use super::*;
use crate::session_sync::{APPROVAL_KEYS, SealedApproval};

/// Copies in one `GET /v1/devices/{id}/keys` page.
const KEY_PAGE: usize = 500;
/// Pages one listing reads at most.
const MAX_KEY_PAGES: usize = 40;

/// One of this device's copies in Gateway.
#[derive(Clone)]
pub(super) struct Held {
    epoch: u64,
    locked: Vec<u8>,
    /// When Gateway stored it, if it said.
    at: Option<String>,
    sender: String,
}

/// What [`GatewayBackend::plan_forwarding`] read: this device's copies of the threads it forwards, and the versions each
/// other device holds.
pub(super) struct Plan {
    held: HashMap<String, Vec<Held>>,
    has: HashMap<String, HashSet<(String, u64)>>,
}

/// A device id or a page cursor that may go in a path or a query as it is.
fn plain(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 128
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b':'))
}

/// Whether `holder` lacks `copy` of `thread`, as `has` lists the versions each device holds.
fn lacks(has: &HashMap<String, HashSet<(String, u64)>>, holder: &str, thread: &str, epoch: u64) -> bool {
    !has.get(holder)
        .is_some_and(|versions| versions.contains(&(thread.to_string(), epoch)))
}

/// Whether `id` is a holder of `trusted` that this device never saw revoked.
fn vouched(trusted: &Trusted, revoked: &HashSet<String>, id: &str) -> bool {
    !revoked.contains(id) && trusted.holders.iter().any(|holder| holder.id == id)
}

/// The newest copy's time, for newest-first order. A thread with no stored time goes last.
fn newest(copies: &[Held]) -> Option<&str> {
    copies.iter().filter_map(|copy| copy.at.as_deref()).max()
}

impl GatewayBackend {
    /// Every copy Gateway keeps for `device`, page by page (`GET /v1/devices/{id}/keys`).
    async fn copies_of(&self, device: &str) -> std::result::Result<Vec<Value>, String> {
        if !plain(device) {
            return Err(INVALID_ANSWER.to_string());
        }
        let mut copies = Vec::new();
        let mut after: Option<String> = None;
        for _ in 0..MAX_KEY_PAGES {
            let mut path = format!("/v1/devices/{device}/keys?limit={KEY_PAGE}");
            if let Some(after) = &after {
                path.push_str(&format!("&after={after}"));
            }
            let page = self.client.get(&path).await.map_err(|error| refusal(&error))?;
            let keys = page.get("keys").and_then(Value::as_array).ok_or(INVALID_ANSWER)?;
            copies.extend(keys.iter().cloned());
            match page.get("nextAfter").and_then(Value::as_str) {
                Some(next) if plain(next) && after.as_deref() != Some(next) => after = Some(next.to_string()),
                Some(_) => return Err(INVALID_ANSWER.to_string()),
                None => break,
            }
        }
        Ok(copies)
    }

    /// The versions of each thread's key Gateway keeps for `device`.
    async fn versions_of(&self, device: &str) -> std::result::Result<HashSet<(String, u64)>, String> {
        let copies = self.copies_of(device).await?;
        Ok(copies
            .iter()
            .filter_map(|copy| {
                let thread = copy.get("threadId").and_then(Value::as_str)?;
                let epoch = copy
                    .get("keyVersion")
                    .and_then(Value::as_i64)
                    .and_then(|version| i32::try_from(version).ok())
                    .and_then(e2e::epoch_of)?;
                Some((thread.to_string(), epoch))
            })
            .collect())
    }

    /// This device's copies of threads not in its own key store, by thread, each checked as
    /// [`GatewayBackend::gateway_copy`] checks one: only the ones a device in `trusted` signed. A thread in the key store
    /// is this device's own: `prepare` and the approval give its keys.
    async fn forwarded_copies(&self, trusted: &Trusted) -> std::result::Result<HashMap<String, Vec<Held>>, String> {
        let mut held: HashMap<String, Vec<Held>> = HashMap::new();
        for copy in self.copies_of(&trusted.me.id).await? {
            let Some(thread) = copy.get("threadId").and_then(Value::as_str) else {
                continue;
            };
            if thread_path(thread).is_err() || !self.keys.all(thread).is_ok_and(|stored| stored.is_empty()) {
                continue;
            }
            let Ok((epoch, locked, true)) = read_copy(&copy, thread, trusted) else {
                continue;
            };
            // `read_copy` verified the signature of the device this names, so a copy without it never gets here.
            let Some(sender) = copy.get("senderDeviceId").and_then(Value::as_str) else {
                continue;
            };
            let at = copy.get("createdAt").and_then(Value::as_str).map(str::to_string);
            held.entry(thread.to_string()).or_default().push(Held {
                epoch,
                locked,
                at,
                sender: sender.to_string(),
            });
        }
        Ok(held)
    }

    /// The trust a seal goes by: the directory (read within [`DIRECTORY_FRESH`]), the revocations this device
    /// remembers, which a Gateway that lists a revoked device as trusted again cannot undo, and the holders admitted
    /// here. A signer is checked against every trusted holder; a recipient must be admitted here too (`only_admitted`).
    async fn trust_now(&self) -> std::result::Result<(Trusted, HashSet<String>, BTreeSet<String>), String> {
        let (trusted, admitted) = self.directory_fresh_admitted().await?;
        Ok((trusted, self.keys.memory(&self.owner)?.revoked, admitted))
    }

    /// The contract's `forwardable`: the threads this device holds only through its copies in Gateway, that a device it
    /// trusts lacks, the newest first. It lists this device's copies and each other trusted device's once, and keeps
    /// them for [`GatewayBackend::forward`]. Nothing while forwarding is off.
    pub(super) async fn plan_forwarding(&self) -> std::result::Result<Vec<String>, String> {
        if !self.forwards {
            return Ok(Vec::new());
        }
        let (trusted, revoked, admitted) = self.trust_now().await?;
        let held = self.forwarded_copies(&trusted).await?;
        let others: Vec<&str> = trusted
            .holders
            .iter()
            .map(|holder| holder.id.as_str())
            .filter(|id| *id != trusted.me.id && !revoked.contains(*id) && admitted.contains(*id))
            .collect();
        let mut has = HashMap::new();
        if !held.is_empty() {
            for id in &others {
                has.insert(id.to_string(), self.versions_of(id).await?);
            }
        }
        let mut lacking: Vec<(&String, Option<&str>)> = held
            .iter()
            .filter(|(thread, copies)| {
                copies
                    .iter()
                    .any(|copy| others.iter().any(|id| lacks(&has, id, thread, copy.epoch)))
            })
            .map(|(thread, copies)| (thread, newest(copies)))
            .collect();
        lacking.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        let threads = lacking.into_iter().map(|(thread, _)| thread.clone()).collect();
        *self.forwarding.lock().unwrap_or_else(|p| p.into_inner()) = Some(Plan { held, has });
        Ok(threads)
    }

    /// The contract's `forward_keys`, from the last plan. Trust is read again before each seal: a device revoked since
    /// the plan, or remembered as revoked, gets nothing, and a copy whose signer is no longer trusted is not forwarded.
    /// Answers the threads a Gateway call failed for.
    pub(super) async fn forward(&self, threads: &[String]) -> std::result::Result<Vec<String>, String> {
        let (held, mut has) = {
            let plan = self.forwarding.lock().unwrap_or_else(|p| p.into_inner());
            let Some(plan) = plan.as_ref() else {
                return Ok(Vec::new());
            };
            let held: HashMap<String, Vec<Held>> = threads
                .iter()
                .filter_map(|thread| Some((thread.clone(), plan.held.get(thread)?.clone())))
                .collect();
            (held, plan.has.clone())
        };
        let mut failed = Vec::new();
        for thread in threads {
            let Some(copies) = held.get(thread) else {
                continue;
            };
            for copy in copies {
                let Ok((trusted, revoked, admitted)) = self.trust_now().await else {
                    failed.push(thread.clone());
                    break;
                };
                if !vouched(&trusted, &revoked, &copy.sender) {
                    continue;
                }
                // Read again before each seal: a device the person refused here since the plan gets nothing.
                let lacking: Vec<&Holder> = trusted
                    .holders
                    .iter()
                    .filter(|holder| {
                        holder.id != trusted.me.id
                            && !revoked.contains(&holder.id)
                            && admitted.contains(&holder.id)
                            && has.contains_key(&holder.id)
                            && lacks(&has, &holder.id, thread, copy.epoch)
                    })
                    .collect();
                if lacking.is_empty() {
                    continue;
                }
                if self.seal_copy(thread, copy, &trusted.me, &lacking).await.is_err() {
                    failed.push(thread.clone());
                    break;
                }
                for holder in lacking {
                    has.entry(holder.id.clone())
                        .or_default()
                        .insert((thread.clone(), copy.epoch));
                }
            }
        }
        if let Some(plan) = self.forwarding.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
            plan.has.extend(has);
        }
        Ok(failed)
    }

    /// Opens this device's `copy` of `thread`'s key and seals it for `holders`. A version this computer keeps in its own
    /// key store goes the way `prepare` publishes it, so its record of whom it gave the key stays whole.
    async fn seal_copy(
        &self,
        thread: &str,
        copy: &Held,
        me: &Holder,
        holders: &[&Holder],
    ) -> std::result::Result<(), String> {
        let key = self
            .device
            .unlock_content_key(thread, copy.epoch, &me.id, &copy.locked)
            .map_err(|_| CRYPTO)?;
        if self.keys.all(thread)?.iter().any(|stored| stored.epoch == copy.epoch) {
            let _one = self.preparing.lock().await;
            return self.publish(thread, &key, me, holders).await;
        }
        for chunk in holders.chunks(MAX_COPIES) {
            let body = self.copies(thread, &key, me, chunk)?;
            self.client
                .put(&format!("/v1/threads/{thread}/keys"), body)
                .await
                .map_err(|error| refusal(&error))?;
        }
        Ok(())
    }

    /// After an approval's own keys, while forwarding is on: this device's verified copies of other devices' threads,
    /// the newest first, a whole thread at a time, until `sealed` holds [`APPROVAL_KEYS`] copies.
    pub(super) async fn forwarded_approval(
        &self,
        recipient: &Holder,
        trusted: &Trusted,
        sealed: &mut SealedApproval,
    ) -> std::result::Result<(), String> {
        let mut held: Vec<(String, Vec<Held>)> = self.forwarded_copies(trusted).await?.into_iter().collect();
        held.sort_by(|a, b| newest(&b.1).cmp(&newest(&a.1)).then_with(|| a.0.cmp(&b.0)));
        // Read again: a revocation seen while the copies were listed counts.
        let revoked = self.keys.memory(&self.owner)?.revoked;
        if revoked.contains(&recipient.id) {
            return Ok(());
        }
        for (thread, copies) in held {
            let copies: Vec<&Held> = copies
                .iter()
                .filter(|copy| vouched(trusted, &revoked, &copy.sender))
                .collect();
            if copies.is_empty() {
                continue;
            }
            if sealed.keys.len() + copies.len() > APPROVAL_KEYS {
                break;
            }
            // A whole thread or none of it: a copy that does not open leaves the thread to forwarding later.
            let thread_copies: std::result::Result<Vec<_>, String> = copies
                .into_iter()
                .map(|copy| {
                    let key = self
                        .device
                        .unlock_content_key(&thread, copy.epoch, &trusted.me.id, &copy.locked)
                        .map_err(|_| CRYPTO)?;
                    Ok(self.approval_copy(&thread, &key, recipient)?)
                })
                .collect();
            match thread_copies {
                Ok(thread_copies) => sealed.keys.extend(thread_copies),
                Err(error) => eprintln!(
                    "nexus-workbench: the approval of {} goes without the forwarded keys of a thread, they could not be sealed ({error})",
                    recipient.id
                ),
            }
        }
        Ok(())
    }
}
