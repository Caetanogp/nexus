use super::*;

fn facts(view: StripView) -> StripFacts {
    StripFacts {
        view,
        plain: false,
        empty_chat: false,
        panel: false,
    }
}

#[test]
fn each_view_draws_its_own_strip() {
    assert_eq!(strip_kind(facts(StripView::Home)), StripKind::Home { plain: false });
    assert_eq!(
        strip_kind(StripFacts {
            plain: true,
            ..facts(StripView::Home)
        }),
        StripKind::Home { plain: true }
    );
    assert_eq!(strip_kind(facts(StripView::Code)), StripKind::Session);
    assert_eq!(strip_kind(facts(StripView::Chat)), StripKind::Chat);
    assert_eq!(strip_kind(facts(StripView::Other)), StripKind::None);
}

#[test]
fn an_empty_chat_names_where_it_runs_except_in_the_panel() {
    let empty = StripFacts {
        empty_chat: true,
        ..facts(StripView::Chat)
    };
    assert_eq!(strip_kind(empty), StripKind::NewChat);
    assert_eq!(strip_kind(StripFacts { panel: true, ..empty }), StripKind::Chat);
}

#[test]
fn send_waits_for_something_to_send_at_rest() {
    // Nothing typed: no Send, as Claude's composer.
    assert!(!send_shown(false, false, true, false, false));
    // Something typed: Send, even faded by a block or a budget.
    assert!(send_shown(true, false, true, false, false));
    assert!(send_shown(true, false, false, true, false));
}

#[test]
fn while_a_turn_runs_only_a_code_session_shows_send() {
    // A Code session queues with Send once it can send.
    assert!(send_shown(true, true, true, true, false));
    assert!(!send_shown(true, true, true, false, false));
    // A chat's Queue stands in for Send.
    assert!(!send_shown(true, true, false, true, false));
}

#[test]
fn a_session_just_started_keeps_the_homes_send() {
    assert!(send_shown(false, true, true, false, true));
}

#[test]
fn a_start_leaves_the_strip_its_home_showed() {
    assert_eq!(leaving_kind(StripKind::Chat, false), StripKind::NewChat);
    assert_eq!(leaving_kind(StripKind::Session, true), StripKind::Home { plain: true });
}

#[test]
fn a_wide_box_names_every_chip() {
    let tier = strip_tier(760.);
    assert!(!tier.where_icons && tier.plan_chevron && tier.effort);
    assert!(!tier.short_project && !tier.two_rows);
    assert_eq!(strip_tier(600.), tier);
}

#[test]
fn a_medium_box_keeps_icons_for_section_and_machine() {
    let tier = strip_tier(560.);
    assert!(tier.where_icons && !tier.plan_chevron);
    assert!(tier.effort && !tier.short_project);
}

#[test]
fn a_narrow_box_moves_the_effort_into_the_panel() {
    let tier = strip_tier(480.);
    assert!(!tier.effort && tier.short_project);
    assert!(!tier.two_rows);
}

#[test]
fn the_gauge_sheds_its_number_before_the_model_chip_truncates() {
    assert!(strip_tier(480.).gauge_number);
    assert!(strip_tier(440.).gauge_number);
    let tier = strip_tier(420.);
    assert!(!tier.gauge_number && !tier.two_rows);
}

#[test]
fn a_panel_box_takes_two_rows() {
    assert!(strip_tier(340.).two_rows);
    assert!(!strip_tier(360.).two_rows);
}
