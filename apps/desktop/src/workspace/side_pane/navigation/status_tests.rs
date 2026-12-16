use super::*;

#[test]
fn following_shows_nothing() {
    assert_eq!(resume_label(false, 0), None);
    assert_eq!(
        resume_label(false, 3),
        None,
        "missed updates do not show while it follows"
    );
}

#[test]
fn paused_offers_the_way_back_and_counts_what_it_missed() {
    assert_eq!(resume_label(true, 0).as_deref(), Some("Resume following"));
    assert_eq!(resume_label(true, 2).as_deref(), Some("Resume following · 2 new"));
}

#[test]
fn the_tip_says_why_it_paused_and_names_the_newest_update() {
    let changes = Target::Changes("src/a.rs".into());
    assert_eq!(
        resume_tip(Some(&changes)),
        format!(
            "Paused: you clicked in the Workbench. Newest: {}. Click to follow the agent again.",
            changes.label()
        )
    );
    assert_eq!(
        resume_tip(None),
        "Paused: you clicked in the Workbench. Click to follow the agent again."
    );
}

#[test]
fn a_longer_label_takes_more_room() {
    assert!(pill_width("Resume following · 2 new") > pill_width("Resume following"));
    assert!(pill_width("Resume following") > 100.);
}
