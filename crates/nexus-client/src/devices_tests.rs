use super::*;

#[test]
fn paths_name_each_route_once() {
    assert_eq!(approve("dev_1"), "/v1/devices/dev_1/approve");
    assert_eq!(revoke("dev_1"), "/v1/devices/dev_1/revoke");
}

#[test]
fn last_seen_is_read_on_this_computers_clock_by_gateways_ages() {
    // Gateway's clock runs an hour ahead of this one: the ages still hold.
    let gateway_now = 10_000_000 + 3_600_000;
    let answer = serde_json::json!({
        "devices": [
            { "deviceId": "dev_phone", "lastSeenAt": gateway_now - 20_000 },
            { "deviceId": "dev_old", "lastSeenAt": gateway_now - 600_000 },
            { "deviceId": 7, "lastSeenAt": gateway_now },
        ],
        "serverTime": gateway_now,
    });
    let now = 10_000_000;
    let seen = last_seen(&answer, now);
    assert_eq!(seen.len(), 2, "a malformed row is left out");
    assert_eq!(seen["dev_phone"], now - 20_000);
    assert_eq!(seen["dev_old"], now - 600_000);
    assert!(online(seen["dev_phone"], now));
    assert!(!online(seen["dev_old"], now));
    assert!(!online(now - ONLINE_MS, now));
    assert!(
        last_seen(&serde_json::json!({ "devices": [] }), now).is_empty(),
        "no serverTime, no data"
    );
}
