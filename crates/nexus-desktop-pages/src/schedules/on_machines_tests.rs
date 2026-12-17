use super::*;
use crate::machines::tests::{Fake, machines, settings, until};

/// A schedule an agent on the server added: off, as `schedule_session` saves it.
fn agent_schedule(id: &str) -> serde_json::Value {
    json!({
        "id": id, "projectId": "p1", "title": "Triage", "prompt": "Triage the new issues.", "agent": "claude",
        "model": null, "permissionMode": "default", "effort": null, "via": "nexus", "worktree": true,
        "when": { "kind": "interval", "minutes": 60 }, "enabled": false, "maxRunsPerDay": 12, "catchUp": true,
        "createdAt": 1, "createdBy": "t_agent", "anchor": 1, "nextRunAt": null, "day": 0, "runsOnDay": 0, "runs": [],
        "webhook": false,
    })
}

/// A connected server's schedules list under its name, and the person turns one on and off and deletes it there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_servers_schedules_list_and_change_on_its_host() {
    let fake = Fake::new(nexus_workbench::api::PROTOCOL);
    let machines = machines(&fake);
    machines.sync(&settings(&[("m1", "me@box")]));
    until("the overview", || !machines.projects().is_empty()).await;
    // No schedules there: the machine is not listed.
    assert!(read(machines.clone()).await.is_empty());
    if let Ok(mut host) = fake.host.lock() {
        host.schedules = vec![agent_schedule("s_1"), agent_schedule("s_2")];
    }
    let listed = read(machines.clone()).await;
    assert_eq!(listed.len(), 1);
    let on = &listed[0];
    assert_eq!((on.machine.as_str(), on.name.as_str()), ("m1", "m1"));
    assert_eq!(on.schedules.len(), 2);
    assert_eq!(
        detail(on, &on.schedules[0].schedule),
        "api · Every hour · Claude Code · Off · On m1 · Added by an agent"
    );

    let on_again = toggle(machines.clone(), "m1".into(), "s_1".into()).await;
    assert!(on_again.is_ok_and(|view| view.schedule.enabled));
    let off = toggle(machines.clone(), "m1".into(), "s_1".into()).await;
    assert!(off.is_ok_and(|view| !view.schedule.enabled));

    assert_eq!(delete(machines.clone(), "m1".into(), "s_2".into()).await, Ok(()));
    let listed = read(machines.clone()).await;
    assert_eq!(listed[0].schedules.len(), 1);
    assert_eq!(
        toggle(machines.clone(), "m1".into(), "s_2".into()).await.map(|_| ()),
        Err("That schedule is gone.".into())
    );

    // A server that leaves lists nothing.
    machines.sync(&settings(&[]));
    assert!(read(machines).await.is_empty());
}

#[test]
fn keys_are_per_machine() {
    assert_ne!(key("m1", "s_1"), key("m2", "s_1"));
    let on = OnMachine {
        machine: "m1".into(),
        name: "Box".into(),
        schedules: Vec::new(),
        projects: vec![("p1".into(), "api".into())],
    };
    assert_eq!(on.project("p1"), "api");
    assert_eq!(on.project("p9"), "A closed project");
}
