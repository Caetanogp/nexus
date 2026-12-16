use serde_json::{Value, json};

use super::*;

#[test]
fn paths_name_each_route_once_and_encode_segments() {
    assert_eq!(team_threads(None), "/v1/threads?scope=team&limit=50");
    assert_eq!(
        team_threads(Some("a b&c")),
        "/v1/threads?scope=team&limit=50&person=a%20b%26c"
    );
    assert_eq!(thread("t/1"), "/v1/threads/t%2F1");
    assert_eq!(thread_presence("t1"), "/v1/threads/t1/presence");
    assert_eq!(thread_follow("t1"), "/v1/threads/t1/follow");
    assert_eq!(thread_stream("t 1"), "/v1/threads/t%201/stream?after=-1");
}

#[test]
fn org_settings_read_leniently() {
    let on: OrgSettings = read(&json!({ "multiplayerSessions": true, "other": 1 }));
    assert_eq!(on.multiplayer_sessions, Some(true));
    assert_eq!(
        read::<OrgSettings>(&json!({ "multiplayerSessions": false })).multiplayer_sessions,
        Some(false)
    );
    assert_eq!(
        read::<OrgSettings>(&json!({ "multiplayerSessions": "yes" })).multiplayer_sessions,
        None
    );
    assert_eq!(read::<OrgSettings>(&json!({})).multiplayer_sessions, None);
    assert_eq!(read::<OrgSettings>(&json!([true])).multiplayer_sessions, None);
    assert_eq!(read::<OrgSettings>(&Value::Null).multiplayer_sessions, None);
}

#[test]
fn followed_threads_read_strictly() {
    let list: Threads<Followed> = serde_json::from_value(json!({ "threads": [
        { "threadId": "t1", "personId": "ana", "agent": "claude", "status": "running", "lastSeq": 3 },
        { "threadId": "t2", "personId": "bo", "agent": null }
    ], "nextBefore": null }))
    .expect("a list");
    assert_eq!(list.threads.len(), 2);
    assert_eq!(list.threads[0].agent.as_deref(), Some("claude"));
    assert_eq!(
        (list.threads[1].agent.as_deref(), list.threads[1].status.as_deref()),
        (None, None)
    );

    assert!(serde_json::from_value::<Threads<Followed>>(json!({ "error": "no" })).is_err());
    assert!(serde_json::from_value::<Threads<Followed>>(json!({ "threads": [{ "threadId": "t1" }] })).is_err());
    assert!(
        serde_json::from_value::<Threads<Followed>>(json!({ "threads": [{ "threadId": "t1", "personId": 7 }] }))
            .is_err()
    );
}
