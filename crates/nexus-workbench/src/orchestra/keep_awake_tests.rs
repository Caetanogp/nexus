use super::*;

const NOW: i64 = 1_800_000_000_000;

fn args(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

fn answer(result: &Value) -> Value {
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    serde_json::from_str(text).unwrap_or(Value::Null)
}

fn machine() -> (tempfile::TempDir, MachineAwake) {
    let dir = tempfile::tempdir().expect("temp dir");
    let awake = MachineAwake::load(&dir.path().join("keep-awake.json"));
    (dir, awake)
}

#[test]
fn an_agent_holds_the_machine_with_its_reason_and_ends_its_own_hold() {
    let (_dir, awake) = machine();
    let held = apply(
        Some(&awake),
        "s1",
        &args(json!({"minutes": 30, "reason": "deploy"})),
        NOW,
    );
    assert_eq!(held["isError"], false);
    assert_eq!(answer(&held)["hold"]["until"], NOW + 30 * 60_000);
    assert_eq!(answer(&held)["hold"]["thread"], "s1");
    let ended = apply(
        Some(&awake),
        "s1",
        &args(json!({"minutes": 0, "reason": "done"})),
        NOW + 60_000,
    );
    assert_eq!(ended["isError"], false);
    assert_eq!(awake.hold(NOW + 60_000), None);
}

#[test]
fn only_an_agent_on_a_cloud_machine_is_offered_the_tool() {
    use super::super::{AppActions, Toolsets, definitions};
    let listed = |toolsets| {
        definitions(toolsets, false, crate::linked::SubsessionAgents::all())
            .iter()
            .any(|tool| tool["name"] == NAME)
    };
    let everything_else = Toolsets {
        crew: true,
        report: true,
        terminal: true,
        app: AppActions::Full,
        ..Toolsets::default()
    };
    assert!(!listed(everything_else));
    assert!(listed(Toolsets {
        awake: true,
        ..everything_else
    }));
}

#[test]
fn an_agent_cannot_end_the_persons_hold() {
    let (_dir, awake) = machine();
    awake
        .keep_awake(Duration::from_secs(3600), HeldBy::Person, "", "", NOW)
        .expect("held");
    let refused = apply(Some(&awake), "s1", &args(json!({"minutes": 0, "reason": "done"})), NOW);
    assert_eq!(answer(&refused)["code"], "person_hold");
    assert!(awake.hold(NOW).is_some());
}

#[test]
fn off_a_cloud_machine_or_with_bad_input_it_refuses() {
    let (_dir, awake) = machine();
    let off = apply(None, "s1", &args(json!({"minutes": 30, "reason": "x"})), NOW);
    assert_eq!(answer(&off)["code"], "not_cloud");
    for bad in [
        json!({"minutes": 481, "reason": "x"}),
        json!({"minutes": -1, "reason": "x"}),
        json!({"minutes": 30}),
        json!({"minutes": 30, "reason": "  "}),
        json!({"minutes": 30, "reason": "x", "until": 5}),
    ] {
        assert_eq!(
            answer(&apply(Some(&awake), "s1", &args(bad.clone()), NOW))["code"],
            "bad_input",
            "{bad}"
        );
    }
    assert_eq!(awake.hold(NOW), None);
}
