//! The person's bounded result snapshot over the authenticated Workbench transport.

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::Workbench;
use crate::linked::OrchCode;
use crate::linked::results::ResultTurnEnd;

pub const CALL: &str = "wb_session_result_snapshot";

/// Base64 for 8 MiB plus the reply envelope fits the relay's 16 MiB message and frame limits.
pub const MAX_RESULT_MIB: usize = 8;
pub const MAX_RESULT_BYTES: usize = MAX_RESULT_MIB * 1024 * 1024;
const MAX_ENCODED_BYTES: usize = MAX_RESULT_BYTES.div_ceil(3) * 4;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub thread_id: String,
    pub child_id: String,
    pub turn_end_seq: ResultTurnEnd,
    /// When copying a displayed snapshot, verify it again without sending its text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<Digest>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Digest([u8; 32]);

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Body(Body),
    Confirmed,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Body {
    #[serde(with = "wire_text")]
    pub text: String,
    pub digest: Digest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    Unavailable,
    Denied,
    Halted,
    Retryable,
    UpdateRequired,
    Asleep,
    TooLarge,
}

pub type Reply = Result<Answer, Failure>;

impl Body {
    pub fn new(text: String) -> Result<Self, Failure> {
        if text.len() > MAX_RESULT_BYTES {
            return Err(Failure::TooLarge);
        }
        let digest = digest(&text);
        Ok(Self { text, digest })
    }

    pub fn matches_digest(&self) -> bool {
        digest(&self.text) == self.digest
    }
}

fn digest(text: &str) -> Digest {
    Digest(Sha256::digest(text.as_bytes()).into())
}

impl Request {
    pub(crate) fn read(self, workbench: &Workbench) -> Reply {
        if workbench
            .reader()
            .thread(&self.thread_id)
            .map_err(|_| Failure::Retryable)?
            .is_none()
        {
            return Err(Failure::Unavailable);
        }
        // The existing reader determines provenance and confirms delivery once for this request.
        let text = workbench
            .verified_session_result(&self.thread_id, &self.child_id, self.turn_end_seq.into())
            .map_err(|error| match error.code {
                OrchCode::BadInput | OrchCode::Off | OrchCode::NotYourSession => Failure::Unavailable,
                OrchCode::OrgMismatch => Failure::Denied,
                OrchCode::Halted => Failure::Halted,
                OrchCode::Failed => Failure::Retryable,
                _ => Failure::Denied,
            })?;
        if text.len() > MAX_RESULT_BYTES {
            return Err(Failure::TooLarge);
        }
        match self.expected {
            Some(expected) if digest(&text) == expected => Ok(Answer::Confirmed),
            Some(_) => Err(Failure::Unavailable),
            None => Ok(Answer::Body(Body::new(text)?)),
        }
    }
}

pub fn transport_failure(error: &str) -> Failure {
    if error == format!("Unknown command {CALL}.") {
        Failure::UpdateRequired
    } else {
        Failure::Retryable
    }
}

mod wire_text {
    use super::*;

    pub(super) fn serialize<S: serde::Serializer>(text: &str, serializer: S) -> Result<S::Ok, S::Error> {
        if text.len() > MAX_RESULT_BYTES {
            return Err(serde::ser::Error::custom("Result exceeds its byte limit"));
        }
        serializer.serialize_str(&base64::engine::general_purpose::STANDARD.encode(text))
    }

    pub(super) fn deserialize<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
        let encoded = String::deserialize(deserializer)?;
        // Count the decoded bytes including padding before allocating a decoded buffer.
        let padding = if encoded.ends_with("==") {
            2
        } else {
            usize::from(encoded.ends_with('='))
        };
        if encoded.len() > MAX_ENCODED_BYTES || (encoded.len() / 4 * 3).saturating_sub(padding) > MAX_RESULT_BYTES {
            return Err(serde::de::Error::custom("Result exceeds its byte limit"));
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(serde::de::Error::custom)?;
        String::from_utf8(bytes).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_maximum_utf8_result_fits_a_reply_and_round_trips_unchanged() {
        let mut text = "é\0".repeat(MAX_RESULT_BYTES / 3);
        text.extend(std::iter::repeat_n('\0', MAX_RESULT_BYTES % 3));
        assert_eq!(text.len(), MAX_RESULT_BYTES);
        let body = Body::new(text.clone()).expect("exactly the byte limit");
        let complete: Reply = Ok(Answer::Body(body));
        let wire = crate::api::Reply {
            id: u64::MAX,
            answer: crate::api::Answer::Ok(serde_json::to_value(complete).expect("encoded result")),
        };
        let payload = serde_json::to_vec(&wire).expect("serialized reply");
        assert!(payload.len() < 16 * 1024 * 1024);
        let decoded: crate::api::Reply = serde_json::from_slice(&payload).expect("parsed reply");
        let crate::api::Answer::Ok(value) = decoded.answer else {
            panic!("expected a successful reply")
        };
        let Ok(Answer::Body(body)) = serde_json::from_value::<Reply>(value).expect("parsed result") else {
            panic!("expected body")
        };
        assert_eq!(body.text, text);
        text.push('🙂');
        assert_eq!(Body::new(text), Err(Failure::TooLarge));
    }

    #[test]
    fn rejects_a_base64_reply_whose_padding_would_exceed_the_decoded_limit() {
        let encoded = "A".repeat(MAX_ENCODED_BYTES);
        let value = serde_json::json!({ "text": encoded, "digest": digest("") });
        let error = serde_json::from_value::<Body>(value).expect_err("one byte over the limit");
        assert!(error.to_string().contains("exceeds its byte limit"));
    }
}
