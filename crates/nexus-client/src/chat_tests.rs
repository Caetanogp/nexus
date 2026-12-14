use super::*;

#[test]
fn paths_name_each_route_once_and_encode_ids() {
    assert_eq!(SESSIONS, "/v1/chat/sessions");
    assert_eq!(RECENT, "/v1/chat/sessions?limit=50&archived=exclude");
    assert_eq!(ARCHIVED, "/v1/chat/sessions?limit=50&archived=only");
    assert_eq!(VOICE_SOCKET, "/v1/chat/voice-token");
    assert_eq!(VOICE_SPEECH, "/v1/chat/voice-speech");
    assert_eq!(COMPLETIONS, "/v1/chat/completions");
    assert_eq!(session("a b/c'"), "/v1/chat/sessions/a%20b%2Fc'");
    assert_eq!(session_form("a b/c'"), "/v1/chat/sessions/a+b%2Fc%27");
    assert_eq!(messages("s 1"), "/v1/chat/sessions/s%201/messages");
    assert_eq!(attachment("s 1", "a/1"), "/v1/chat/sessions/s%201/attachments/a%2F1");
    assert_eq!(rewind("s 1"), "/v1/chat/sessions/s%201/rewind");
    assert_eq!(suggest("s 1"), "/v1/chat/sessions/s%201/suggest");
}

#[test]
fn tells_chat_routes_apart() {
    assert!(is_chat("/v1/chat/sessions"));
    assert!(is_chat("/v1/chat/voice-token"));
    assert!(!is_chat("/v1/chats"));
    assert!(is_in_session("/v1/chat/sessions/s1"));
    assert!(!is_in_session("/v1/chat/sessions?limit=50"));
}
