use super::*;

fn gateway_error(status: u16) -> nexus_client::Error {
    nexus_client::Error::Core(Box::new(nexus_client::CoreError {
        status,
        code: None,
        message: String::new(),
        interval: None,
        details: None,
    }))
}

#[test]
fn only_a_lasting_refusal_stops_the_retries() {
    assert!(refused_for_good(&gateway_error(404)), "an unknown session never ends");
    for status in [401, 403, 408, 429, 500, 503] {
        assert!(
            !refused_for_good(&gateway_error(status)),
            "{status} is worth asking again"
        );
    }
}

#[test]
fn an_exit_code_gateway_cannot_take_is_sent_as_a_failure() {
    let end = |exit_code| ProcessEnd {
        exit_code,
        signal: Some("SIGKILL".into()),
        duration_ms: 1500,
    };
    assert_eq!(
        body(&end(-9)),
        json!({ "exitCode": 1, "durationMs": 1500, "signal": "SIGKILL" })
    );
    assert_eq!(body(&end(137))["exitCode"], 137);
}
