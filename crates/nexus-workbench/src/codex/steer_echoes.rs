//! Confirm Codex inputs independently of the turn whose draft they can interrupt.

use std::collections::HashMap;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::driver::InputOrigin;

const MAX_STEERS: usize = 4096;
type InputDigest = [u8; 32];

#[derive(Default)]
pub(super) struct SteerEchoes {
    pending: HashMap<String, Echo>,
    matches: Option<HashMap<InputDigest, Option<String>>>,
    initial: Option<InitialEcho>,
    latest_order: u64,
}

struct InitialEcho {
    digest: InputDigest,
    client_id: Option<String>,
    origins: Option<Vec<InputOrigin>>,
}

struct Echo {
    turn: String,
    order: u64,
    origin: Option<InputOrigin>,
    fingerprint: Option<InputDigest>,
    accepted: bool,
    untagged: bool,
}

pub(super) struct Confirmation {
    pub(super) origin: Option<InputOrigin>,
    pub(super) interrupts: bool,
}

impl SteerEchoes {
    pub(super) fn reset_scope(&mut self, initial: Option<(&Value, Vec<InputOrigin>)>) -> Option<&str> {
        // An untagged echo cannot distinguish a carried input from identical new input.
        let carried: HashMap<_, _> = self
            .pending
            .values()
            .filter_map(|echo| echo.fingerprint.map(|digest| (digest, None)))
            .collect();
        self.initial = initial.and_then(|(input, origins)| {
            let digest = fingerprint(input)?;
            Some(InitialEcho {
                digest,
                client_id: carried.contains_key(&digest).then(|| uuid::Uuid::new_v4().to_string()),
                origins: Some(origins),
            })
        });
        self.matches = Some(carried);
        self.latest_order = 0;
        self.initial.as_ref().and_then(|echo| echo.client_id.as_deref())
    }

    pub(super) fn tagged_initial(&mut self, client_id: &str) -> Option<Vec<InputOrigin>> {
        let echo = self.initial.as_mut()?;
        if echo.client_id.as_deref() == Some(client_id) {
            echo.origins.take()
        } else {
            None
        }
    }

    pub(super) fn reserve(&mut self, turn: &str) -> bool {
        if self.pending.len() < MAX_STEERS {
            return true;
        }
        // Keep the current turn's receipt set intact. If carried entries fill the ledger,
        // forget the oldest outstanding ID before taking new work.
        let oldest = self
            .pending
            .iter()
            .filter(|(_, echo)| echo.turn != turn)
            .min_by_key(|(_, echo)| (echo.accepted, echo.order))
            .map(|(id, _)| id.clone());
        oldest.is_some_and(|id| self.pending.remove(&id).is_some())
    }

    pub(super) fn disable_untagged(&mut self) {
        self.matches = None;
    }

    pub(super) fn sent(
        &mut self,
        client_id: String,
        turn: &str,
        order: u64,
        origin: Option<InputOrigin>,
        fingerprint: Option<InputDigest>,
    ) {
        if let Some(digest) = fingerprint
            && let Some(matches) = &mut self.matches
        {
            if matches.len() >= MAX_STEERS {
                // We cannot prove that an untagged echo is unique after discarding its history.
                self.matches = None;
            } else {
                matches
                    .entry(digest)
                    .and_modify(|id| *id = None)
                    .or_insert_with(|| Some(client_id.clone()));
            }
        }
        self.pending.insert(
            client_id,
            Echo {
                turn: turn.into(),
                order,
                origin,
                fingerprint,
                accepted: false,
                untagged: false,
            },
        );
    }

    pub(super) fn rejected(&mut self, client_id: &str) {
        self.pending.remove(client_id);
    }

    pub(super) fn tagged(&mut self, client_id: &str, turn: &str) -> Option<Confirmation> {
        let echo = self.pending.get(client_id)?;
        if echo.turn != turn && !echo.accepted {
            return None;
        }
        let echo = self.pending.remove(client_id)?;
        let interrupts = echo.turn == turn && echo.order > self.latest_order;
        if interrupts {
            self.latest_order = echo.order;
        }
        Some(Confirmation {
            origin: echo.origin,
            interrupts,
        })
    }

    pub(super) fn accepted(&mut self, client_id: &str, turn: &str, current: bool) -> Option<InputOrigin> {
        let echo = self.pending.get_mut(client_id)?;
        if echo.turn != turn {
            return None;
        }
        echo.accepted = true;
        if current && echo.untagged {
            self.pending.remove(client_id)?.origin
        } else {
            None
        }
    }

    pub(super) fn untagged(&mut self, input: &Value, turn: &str) -> Vec<InputOrigin> {
        let Some(digest) = fingerprint(input) else {
            return vec![];
        };
        if let Some(echo) = &mut self.initial
            && echo.digest == digest
        {
            // A collision with a carried input requires the initial prompt's exact tag.
            return if echo.client_id.is_none() {
                echo.origins.take().unwrap_or_default()
            } else {
                vec![]
            };
        }
        self.unique_untagged(digest, turn).into_iter().collect()
    }

    fn unique_untagged(&mut self, digest: InputDigest, turn: &str) -> Option<InputOrigin> {
        let client_id = self.matches.as_ref()?.get(&digest)?.as_ref()?;
        let echo = self.pending.get_mut(client_id)?;
        if echo.turn != turn {
            return None;
        }
        if echo.accepted {
            self.pending.remove(client_id)?.origin
        } else {
            echo.untagged = true;
            None
        }
    }
}

/// Codex echoes an ordered list of typed UserInput variants. Hash only the fields
/// sent on this path. An unsupported or malformed part cannot prove an untagged match.
pub(super) fn fingerprint(input: &Value) -> Option<InputDigest> {
    let parts = input.as_array()?;
    if parts.is_empty() {
        return None;
    }
    let mut hash = Sha256::new();
    for part in parts {
        let (tag, value) = match part.get("type")?.as_str()? {
            "text" => (b't', part.get("text")?.as_str()?),
            "image" => (b'i', part.get("url")?.as_str()?),
            _ => return None,
        };
        hash.update([tag]);
        hash.update((value.len() as u64).to_le_bytes());
        hash.update(value.as_bytes());
    }
    Some(hash.finalize().into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ambiguous_initial_and_repeated_input_do_not_confirm_an_untagged_steer() {
        let mut echoes = SteerEchoes::default();
        let image = json!([{"type":"image","url":"data:image/png;base64,AAAA"}]);
        echoes.reset_scope(Some((&image, vec![InputOrigin::Message(1)])));
        echoes.sent(
            "initial-collision".into(),
            "first",
            1,
            Some(InputOrigin::Message(11)),
            fingerprint(&image),
        );
        assert!(echoes.accepted("initial-collision", "first", true).is_none());
        assert!(matches!(
            echoes.untagged(&image, "first").as_slice(),
            [InputOrigin::Message(1)]
        ));
        assert!(echoes.untagged(&image, "first").is_empty());
        assert!(echoes.tagged("initial-collision", "first").is_some());

        echoes.reset_scope(None);
        echoes.sent(
            "one".into(),
            "next",
            2,
            Some(InputOrigin::Message(22)),
            fingerprint(&image),
        );
        assert!(echoes.accepted("one", "next", true).is_none());
        assert!(matches!(
            echoes.untagged(&image, "next").as_slice(),
            [InputOrigin::Message(22)]
        ));
        echoes.sent(
            "two".into(),
            "next",
            3,
            Some(InputOrigin::Message(33)),
            fingerprint(&image),
        );
        assert!(echoes.accepted("two", "next", true).is_none());
        assert!(echoes.untagged(&image, "next").is_empty());
        assert!(matches!(
            echoes.tagged("two", "next").and_then(|echo| echo.origin),
            Some(InputOrigin::Message(33))
        ));
    }

    #[test]
    fn carried_receipts_do_not_change_the_new_turns_interruption_order() {
        let mut echoes = SteerEchoes::default();
        let input = json!([{"type":"text","text":"Original input"}]);
        echoes.sent(
            "accepted".into(),
            "first",
            2,
            Some(InputOrigin::Notice("Notice".into())),
            fingerprint(&input),
        );
        echoes.sent(
            "unaccepted".into(),
            "first",
            3,
            Some(InputOrigin::Message(12)),
            fingerprint(&input),
        );
        echoes.sent(
            "rejected".into(),
            "first",
            4,
            Some(InputOrigin::Message(13)),
            fingerprint(&input),
        );
        echoes.rejected("rejected");
        assert!(echoes.accepted("accepted", "first", true).is_none());
        echoes.reset_scope(None);
        assert!(echoes.untagged(&input, "next").is_empty());
        assert!(echoes.tagged("unaccepted", "next").is_none());
        assert!(echoes.tagged("rejected", "next").is_none());
        echoes.sent(
            "earlier-current".into(),
            "next",
            5,
            Some(InputOrigin::Message(14)),
            fingerprint(&input),
        );
        echoes.sent(
            "latest-current".into(),
            "next",
            6,
            Some(InputOrigin::Message(15)),
            fingerprint(&input),
        );
        assert!(
            echoes
                .tagged("latest-current", "next")
                .expect("current receipt")
                .interrupts
        );

        let carry = echoes.tagged("accepted", "next").expect("exact accepted notice");
        assert!(!carry.interrupts);
        assert!(matches!(carry.origin, Some(InputOrigin::Notice(text)) if text == "Notice"));
        assert!(echoes.tagged("accepted", "next").is_none());
        let earlier = echoes
            .tagged("earlier-current", "next")
            .expect("earlier current receipt");
        assert!(
            !earlier.interrupts,
            "carried receipt must not move the successor's interruption watermark"
        );
    }

    #[test]
    fn an_untagged_echo_cannot_choose_between_a_carried_steer_and_a_new_input() {
        let mut echoes = SteerEchoes::default();
        let input = json!([{"type":"text","text":"Repeated input"}]);
        let digest = fingerprint(&input);
        echoes.sent("carried".into(), "first", 1, Some(InputOrigin::Message(1)), digest);
        echoes.accepted("carried", "first", true);

        echoes.reset_scope(Some((&input, vec![InputOrigin::Message(2)])));
        echoes.sent("current".into(), "next", 2, Some(InputOrigin::Message(3)), digest);
        echoes.accepted("current", "next", true);
        assert!(echoes.untagged(&input, "next").is_empty());
        assert!(matches!(
            echoes.tagged("carried", "next").and_then(|echo| echo.origin),
            Some(InputOrigin::Message(1))
        ));
        assert!(matches!(
            echoes.tagged("current", "next").and_then(|echo| echo.origin),
            Some(InputOrigin::Message(3))
        ));
    }

    #[test]
    fn an_inline_image_is_distinct_from_identical_text_bytes_and_part_order() {
        let url = "data:image/png;base64,AAAA";
        let image = json!({"type":"image","url":url});
        let text = json!({"type":"text","text":url});
        assert_ne!(
            fingerprint(&json!([image.clone()])),
            fingerprint(&json!([text.clone()]))
        );
        assert_ne!(
            fingerprint(&json!([image.clone(), text.clone()])),
            fingerprint(&json!([text, image]))
        );
        assert!(fingerprint(&json!([{"type":"image","fileId":"unissued"}])).is_none());
    }
}
