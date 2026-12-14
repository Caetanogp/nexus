use super::*;
use serde_json::json;

fn redactor<const N: usize>(values: [&str; N]) -> Redactor {
    let mut secrets = SecretSet::default();
    secrets.remember(values);
    secrets.snapshot()
}

#[test]
fn replaces_each_exact_occurrence() {
    let redactor = redactor(["fake-secret", "fake-secret"]);
    assert_eq!(
        redactor
            .text("fake-secret/fake-secret FAKE-SECRET fake-secre")
            .as_deref(),
        Some("[redacted]/[redacted] FAKE-SECRET fake-secre")
    );
}

#[test]
fn longer_values_cover_the_shorter_values_inside_them() {
    let redactor = redactor(["fake-secret", "long-fake-secret-suffix", "secret-suffix-end"]);
    assert_eq!(
        redactor.text("long-fake-secret-suffix-end fake-secret").as_deref(),
        Some("[redacted] [redacted]")
    );
}

#[test]
fn ignores_empty_and_short_values() {
    let redactor = redactor(["", "ordinary", "shorter", "été"]);
    assert_eq!(
        redactor.text("ordinary shorter été").as_deref(),
        Some("[redacted] shorter été")
    );
}

#[test]
fn redacts_nested_fields_and_keys_after_json_unescaping() {
    let secret = "fake-\"secret\"";
    let redactor = redactor([secret]);
    let body = json!({
        "input": [{ "name": secret, "count": 2, "valid": true }, null],
        "output": json!({ "response": [secret] }).to_string(),
        (secret): "field with a sensitive name",
    });
    let body_text = body.to_string();
    let sent: Value = serde_json::from_str(&redactor.body(&body_text).expect("body")).expect("event");
    assert_eq!(
        sent,
        json!({
            "input": [{ "name": "[redacted]", "count": 2, "valid": true }, null],
            "output": r#"{"response":["[redacted]"]}"#,
            "[redacted]": "field with a sensitive name",
        })
    );
    assert_eq!(
        redactor.body(r#"{ "unrelated": "keeps its formatting" }"#).as_deref(),
        Some(r#"{ "unrelated": "keeps its formatting" }"#)
    );
}

#[test]
fn the_automaton_rebuilds_only_when_a_new_value_is_learned() {
    let mut secrets = SecretSet::default();
    secrets.remember(["fake-first"]);
    let Redactor::Ready(first) = secrets.snapshot() else {
        panic!("matcher")
    };
    secrets.remember(["fake-first", "short"]);
    let Redactor::Ready(same) = secrets.snapshot() else {
        panic!("matcher")
    };
    assert!(Arc::ptr_eq(&same, &first));

    secrets.remember(["fake-second"]);
    let Redactor::Ready(next) = secrets.snapshot() else {
        panic!("matcher")
    };
    assert!(!Arc::ptr_eq(&next, &first));
    assert!(next.is_match("fake-first") && next.is_match("fake-second"));
}

#[test]
fn the_socket_budget_refuses_new_values_but_acknowledges_known_ones() {
    let mut secrets = SecretSet::default();
    let token = "fake-first";
    let limit = token.len();
    assert!(secrets.remember_socket_token(token, limit));
    assert!(secrets.remember_socket_token(token, limit));
    assert!(!secrets.remember_socket_token("fake-second", limit));
    assert_eq!(secrets.snapshot().text(token).as_deref(), Some(MARKER));
    assert_eq!(secrets.snapshot().text("fake-second"), None);

    secrets.remember(["fake-host-value"]);
    assert!(secrets.remember_socket_token("fake-host-value", limit));
}

#[test]
fn redacting_an_embedded_json_key_preserves_its_position() {
    let mut secrets = SecretSet::default();
    secrets.remember(["fake-json-key-token"]);
    let redactor = secrets.snapshot();
    let mut body = r#"{ "first": 1, "fake-json-key-token": 2, "last": 3 }"#.to_string();
    assert!(redactor.content(&mut body).is_ok());
    assert_eq!(body, r#"{"first":1,"[redacted]":2,"last":3}"#);
}
