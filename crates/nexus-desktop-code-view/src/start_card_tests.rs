use core::prelude::v1::test;

use nexus_workbench::event::{PermissionMode, SessionAgent};
use serde_json::json;

use super::*;

fn choice(location: Option<Location>, cloud: bool) -> StartChoice {
    StartChoice {
        id: "c_1".into(),
        title: "Run the suite".into(),
        prompt: "Run the suite".into(),
        agent: SessionAgent::Codex,
        via: None,
        model: None,
        permission_mode: PermissionMode::Default,
        workspace: "/repo".into(),
        can_remember: true,
        cross_project: false,
        review: None,
        location,
        cloud,
    }
}

const CLOSED: &str = "Your organization has no cloud machines.";

#[test]
fn a_card_with_no_place_to_pick_shows_no_chip() {
    assert_eq!(runs_on(&choice(None, true), Some(RunsOn::Cloud), None), None);
}

#[test]
fn the_chip_starts_where_the_agent_asks_and_follows_the_pick() {
    let cloud = choice(Some(Location::Cloud), true);
    let asked = runs_on(&cloud, None, None).unwrap();
    assert_eq!(
        (asked.picked, asked.asked, asked.closed),
        (RunsOn::Cloud, RunsOn::Cloud, None)
    );
    assert_eq!(asked.line, CLOUD_LINE);

    let here = runs_on(&cloud, Some(RunsOn::Here), None).unwrap();
    assert_eq!((here.picked, here.asked), (RunsOn::Here, RunsOn::Cloud));
    assert_eq!(here.line, cloud.place());

    let local = runs_on(&choice(Some(Location::Local), true), None, None).unwrap();
    assert_eq!(local.picked, RunsOn::Here);
}

#[test]
fn a_closed_cloud_opens_on_this_computer_and_says_why() {
    let asked = runs_on(&choice(Some(Location::Cloud), true), Some(RunsOn::Cloud), Some(CLOSED)).unwrap();
    assert_eq!((asked.picked, asked.asked), (RunsOn::Here, RunsOn::Here));
    assert_eq!((asked.closed, asked.line.as_str()), (Some(CLOSED), CLOSED));

    // A host that can't start a cloud child greys Cloud with the general line; a local request keeps its place line.
    let local = choice(Some(Location::Local), false);
    let view = runs_on(&local, None, None).unwrap();
    assert_eq!(view.closed, Some(unavailable_line(None)));
    assert_eq!(view.line, local.place());
}

#[test]
fn each_answer_sends_its_place() {
    let open = runs_on(&choice(Some(Location::Local), true), Some(RunsOn::Cloud), None);
    let closed = runs_on(&choice(Some(Location::Cloud), true), None, Some(CLOSED));
    let args = |answer: StartAnswer, view: &Option<RunsOnView>| answer.args("lead", "c_1", view.as_ref());
    let base =
        |choice: &str, remember: bool| json!({"threadId":"lead","requestId":"c_1","choice":choice,"remember":remember});
    let with = |mut value: Value, extra: Value| {
        for (key, field) in extra.as_object().unwrap() {
            value[key] = field.clone();
        }
        value
    };

    assert_eq!(
        args(StartAnswer::New, &open),
        with(base("new", false), json!({"location":"cloud"}))
    );
    assert_eq!(args(StartAnswer::Here, &open), base("here", false));
    assert_eq!(args(StartAnswer::AlwaysHere, &open), base("here", true));
    // A card with no chip sends neither, as an older host expects.
    assert_eq!(args(StartAnswer::New, &None), base("new", false));
    assert_eq!(
        args(StartAnswer::AlwaysNew(Some(StartPlace::Cloud)), &None),
        base("new", true)
    );
    assert_eq!(
        args(StartAnswer::AlwaysNew(Some(StartPlace::Local)), &open),
        with(base("new", true), json!({"location":"local","place":"local"}))
    );
    assert_eq!(
        args(StartAnswer::AlwaysNew(Some(StartPlace::Cloud)), &open),
        with(base("new", true), json!({"location":"cloud","place":"cloud"}))
    );
    // Where the agent asks starts this child at the agent's place, on this computer while Cloud can't start.
    assert_eq!(
        args(StartAnswer::AlwaysNew(Some(StartPlace::Agent)), &closed),
        with(base("new", true), json!({"location":"local","place":"agent"}))
    );
}
