use super::*;
use nexus_workbench::antigravity_steps::Call;
use serde_json::json;

const ID: &str = "0b9c8a1e-6f4d-4b2a-9c3e-1d2f3a4b5c6d";

/// An agy profile of its own per test, with the conversation's database path and the tools' output files.
struct Profile(PathBuf);

impl Profile {
    fn new() -> Profile {
        let dir = std::env::temp_dir().join(format!("nexus-agy-reader-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("conversations")).expect("dir");
        Profile(dir)
    }

    fn database(&self) -> PathBuf {
        self.0.join("conversations").join(format!("{ID}.db"))
    }

    fn output(&self, idx: i64, text: &str) {
        let path = output_file(&self.database(), idx).expect("path");
        std::fs::create_dir_all(path.parent().expect("dir")).expect("dir");
        std::fs::write(path, text).expect("write");
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn step(idx: i64, status: Status, body: Body) -> Step {
    Step {
        idx,
        at_ms: Some(1_000 + idx),
        status,
        body,
    }
}

fn prompt(idx: i64, text: &str) -> Step {
    step(idx, Status::Done, Body::Prompt { text: text.into() })
}

fn reply(idx: i64, status: Status, text: &str, calls: Vec<Call>) -> Step {
    step(
        idx,
        status,
        Body::Reply {
            text: text.into(),
            thinking: String::new(),
            calls,
        },
    )
}

fn result(idx: i64, status: Status, call: &str, error: Option<&str>) -> Step {
    step(
        idx,
        status,
        Body::ToolResult {
            call: call.into(),
            error: error.map(String::from),
        },
    )
}

fn read(agy: &mut Antigravity, steps: Vec<Step>) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    for step in steps {
        agy.step(step, 0, &mut out);
    }
    agy.finish(9_000, TurnStatus::Interrupted, &mut out);
    out.into_iter()
        .map(|(at, event)| {
            let mut event = serde_json::to_value(event).expect("event");
            event["at"] = json!(at);
            event
        })
        .collect()
}

#[test]
fn a_turn_reads_as_its_prompt_answer_tools_and_their_output() {
    let profile = Profile::new();
    profile.output(2, "Cargo.toml\nsrc\n");
    profile.output(4, "");
    let mut agy = Antigravity::new(profile.database());
    let call = |id: &str, input: &str| Call {
        id: id.into(),
        name: "run_command".into(),
        input: input.into(),
    };
    let events = read(
        &mut agy,
        vec![
            prompt(0, "list the files"),
            step(
                1,
                Status::Done,
                Body::Reply {
                    text: "Listing them.".into(),
                    thinking: "ls will do".into(),
                    calls: vec![
                        call("call_1", r#"{"CommandLine":"ls"}"#),
                        call("call_2", "not json"),
                        call("call_3", "{}"),
                    ],
                },
            ),
            result(2, Status::Done, "call_1", None),
            result(3, Status::Failed, "call_2", Some("exit status 1")),
            result(4, Status::Background, "call_3", None),
            reply(5, Status::Done, "Done.", vec![]),
            step(6, Status::Done, Body::Compacted),
            step(7, Status::Done, Body::Other),
        ],
    );
    let kinds: Vec<&str> = events
        .iter()
        .map(|event| event["kind"].as_str().expect("kind"))
        .collect();
    assert_eq!(
        kinds,
        [
            "user",
            "turnStart",
            "thinking",
            "text",
            "tool",
            "tool",
            "tool",
            "toolResult",
            "toolResult",
            "toolResult",
            "text",
            "turnEnd",
            "notice"
        ]
    );
    assert_eq!(events[0]["text"], "list the files");
    assert_eq!(events[4]["input"], json!({ "CommandLine": "ls" }), "arguments as JSON");
    assert_eq!(events[5]["input"], "not json", "arguments that are not JSON, as text");
    let results: Vec<_> = events[7..10]
        .iter()
        .map(|event| (event["id"].clone(), event["output"].clone(), event["isError"].clone()))
        .collect();
    assert_eq!(
        results,
        [
            (json!("call_1"), json!("Cargo.toml\nsrc\n"), json!(false)),
            (json!("call_2"), json!("exit status 1"), json!(true)),
            (json!("call_3"), json!(IN_BACKGROUND), json!(false)),
        ]
    );
    assert_eq!(
        events[11]["status"], "completed",
        "a reply with no tool calls ends the turn"
    );
    assert_eq!(events[11]["at"], 1_005);
}

#[test]
fn a_turn_left_open_ends_as_the_next_prompt_or_the_run_says() {
    let profile = Profile::new();
    let mut agy = Antigravity::new(profile.database());
    let calls = vec![Call {
        id: "call_1".into(),
        name: "read_file".into(),
        input: "{}".into(),
    }];
    let ends = |events: &[serde_json::Value]| -> Vec<String> {
        events
            .iter()
            .filter(|event| event["kind"] == "turnEnd")
            .map(|event| event["status"].as_str().expect("status").to_string())
            .collect()
    };
    // Stopped while calling a tool, then asked again; that turn fails, and the run exits with none open.
    let events = read(
        &mut agy,
        vec![
            prompt(0, "first"),
            reply(1, Status::Done, "", calls.clone()),
            prompt(2, "second"),
            reply(3, Status::Failed, "", vec![]),
        ],
    );
    assert_eq!(ends(&events), ["interrupted", "error"]);
    // A turn still open when the run exits ends as the run says.
    let events = read(&mut agy, vec![prompt(4, "third"), reply(5, Status::Done, "", calls)]);
    assert_eq!(ends(&events), ["interrupted"]);
    assert_eq!(events.last().expect("end")["at"], 9_000);
}

#[test]
fn a_reply_after_the_turn_ended_is_a_turn_of_its_own() {
    let profile = Profile::new();
    let mut agy = Antigravity::new(profile.database());
    // agy answers, then a task notice it keeps to itself makes it answer again.
    let events = read(
        &mut agy,
        vec![
            prompt(0, "start the build"),
            reply(1, Status::Done, "Started.", vec![]),
            step(2, Status::Done, Body::Other),
            reply(3, Status::Done, "The build passed.", vec![]),
        ],
    );
    let kinds: Vec<&str> = events
        .iter()
        .map(|event| event["kind"].as_str().expect("kind"))
        .collect();
    assert_eq!(
        kinds,
        ["user", "turnStart", "text", "turnEnd", "turnStart", "text", "turnEnd"]
    );
    assert_eq!(events[4]["turnId"], "agy-3");
}

#[test]
fn a_long_output_is_cut_and_a_missing_one_is_empty() {
    let profile = Profile::new();
    profile.output(1, &"x".repeat(MAX_OUTPUT + 100));
    let mut agy = Antigravity::new(profile.database());
    let events = read(
        &mut agy,
        vec![
            result(1, Status::Done, "call_1", None),
            result(2, Status::Done, "call_2", None),
        ],
    );
    assert_eq!(events[0]["truncated"], true);
    assert!(events[0]["output"].as_str().expect("output").len() <= MAX_OUTPUT + "…".len());
    assert_eq!(events[1]["output"], "");
    assert_eq!(events[1]["truncated"], false);
}
