use super::*;

fn headers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

#[test]
fn a_429_holds_for_its_retry_after() {
    let refused = headers(&[
        ("Retry-After", "7"),
        ("RateLimit-Reset", "9"),
        ("RateLimit-Remaining", "0"),
    ]);
    assert_eq!(hold_for(429, &refused), Some(Duration::from_secs(7)));
}

#[test]
fn a_429_without_retry_after_holds_until_the_reset_or_a_second() {
    assert_eq!(
        hold_for(429, &headers(&[("ratelimit-reset", "12")])),
        Some(Duration::from_secs(12))
    );
    assert_eq!(hold_for(429, &[]), Some(DEFAULT_HOLD));
    // A date is not seconds: the reset, else the default.
    let dated = headers(&[("retry-after", "Wed, 21 Oct 2026 07:28:00 GMT")]);
    assert_eq!(hold_for(429, &dated), Some(DEFAULT_HOLD));
}

#[test]
fn the_last_call_in_a_window_holds_the_next_until_the_reset() {
    let last = headers(&[("RateLimit-Remaining", "0"), ("RateLimit-Reset", "20")]);
    assert_eq!(hold_for(200, &last), Some(Duration::from_secs(20)));
    let left = headers(&[("RateLimit-Remaining", "3"), ("RateLimit-Reset", "20")]);
    assert_eq!(hold_for(200, &left), None, "calls are left");
    assert_eq!(hold_for(200, &[]), None, "a Gateway without the headers holds nothing");
    assert_eq!(
        hold_for(503, &headers(&[("Retry-After", "5")])),
        None,
        "only a 429 names a hold"
    );
}

#[test]
fn a_hold_is_at_most_a_minute() {
    assert_eq!(hold_for(429, &headers(&[("Retry-After", "3600")])), Some(MAX_HOLD));
}

#[test]
fn one_credential_on_one_gateway_shares_one_hold() {
    let base = "http://hold.test:1";
    Hold::of(base, Some("nx_a")).extend(Duration::from_secs(30));
    assert!(
        Hold::of(base, Some("nx_a")).left().is_some(),
        "another client of the same key waits"
    );
    assert_eq!(
        Hold::of(base, Some("nx_b")).left(),
        None,
        "another key has its own window"
    );
    assert_eq!(Hold::of("http://other.test:1", Some("nx_a")).left(), None);
    assert_eq!(Hold::of(base, None).left(), None, "no credential, no shared hold");
}

#[test]
fn clones_share_one_hold_and_a_longer_one_wins() {
    let hold = Hold::default();
    assert_eq!(hold.left(), None);
    let clone = hold.clone();
    clone.extend(Duration::from_secs(30));
    assert!(hold.left().is_some_and(|left| left > Duration::from_secs(29)));
    hold.extend(Duration::from_secs(1));
    assert!(
        clone.left().is_some_and(|left| left > Duration::from_secs(29)),
        "a shorter hold does not cut a longer one"
    );
}
