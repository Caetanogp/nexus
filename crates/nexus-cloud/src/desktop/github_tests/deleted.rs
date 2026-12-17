//! A machine deleted here stays deleted, whatever list was on its way.

use super::*;

#[tokio::test]
async fn a_list_read_before_the_delete_does_not_bring_the_machine_back() {
    let gateway = fake().await;
    let (env, cloud) = cloud(&gateway).await;
    let owner = cloud.inner.owner().expect("signed in");
    let machine = |id: &str| {
        crate::desktop::gateway::GatewayMachine::from_json(&json!({ "id": id, "state": "sleeping" }))
            .expect("a machine")
    };
    let listed = MachineList {
        machines: vec![machine("cm_1"), machine("cm_2")],
        unavailable: None,
    };
    cloud.inner.apply_list(owner, &listed, std::time::Instant::now());
    let known = |env: &TestEnv| {
        let mut ids: Vec<String> = env.settings().machines.into_iter().map(|machine| machine.id).collect();
        ids.sort();
        ids
    };
    assert_eq!(known(&env), ["cm_1", "cm_2"]);

    cloud.delete("cm_1", true).await.expect("deleted");
    assert_eq!(known(&env), ["cm_2"]);
    // Gateway made this answer before it deleted the machine.
    cloud.inner.apply_list(owner, &listed, std::time::Instant::now());
    assert_eq!(known(&env), ["cm_2"]);
}
