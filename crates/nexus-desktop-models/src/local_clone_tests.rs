use super::*;

fn clones() -> LocalClones {
    LocalClones::new(
        PathBuf::from("/p/Checkout"),
        [("k1", "acme/api"), ("k2", "acme/web")].map(|(key, name)| (key.to_string(), name.to_string())),
    )
}

#[test]
fn the_clones_go_in_order_and_end_done() {
    let mut clones = clones();
    assert!(clones.busy());
    assert_eq!(clones.next(), Some(0));
    clones.repos[0].state = CloneState::Running {
        stage: "Receiving objects".into(),
        percent: Some(45),
    };
    assert_eq!(
        clones.step().as_deref(),
        Some("Cloning acme/api (1 of 2): Receiving objects 45%")
    );
    clones.repos[0].state = CloneState::Done;
    assert_eq!(clones.next(), Some(1));
    clones.repos[1].state = CloneState::Done;
    assert!(!clones.busy() && clones.all_done());
    assert_eq!(clones.step(), None);
}

#[test]
fn retry_takes_only_the_failed_ones_again() {
    let mut clones = clones();
    clones.repos[0].state = CloneState::Done;
    clones.repos[1].state = CloneState::Failed("no access".into());
    assert_eq!(clones.failed(), 1);
    assert!(!clones.busy() && !clones.all_done());
    clones.retry();
    assert_eq!(clones.state("k1"), Some(&CloneState::Done));
    assert_eq!(clones.state("k2"), Some(&CloneState::Waiting));
    assert_eq!(clones.next(), Some(1));
}
