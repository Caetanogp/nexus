use nexus_desktop_models::bots::runs::Closed;

use super::closed_line;

#[test]
fn a_company_bots_refused_run_names_the_organization() {
    assert_eq!(
        closed_line(Closed::Refused, Some("Acme"), false),
        "Acme's bot did this run. Only its owner sees the steps."
    );
    assert_eq!(
        closed_line(Closed::Refused, Some("Acme"), true),
        closed_line(Closed::Refused, Some("Acme"), false)
    );
}

#[test]
fn history_off_says_so_for_any_bot() {
    let line = "History is off on this bot's machine, so its steps were not kept.";
    assert_eq!(closed_line(Closed::HistoryOff, None, false), line);
    assert_eq!(closed_line(Closed::HistoryOff, Some("Acme"), false), line);
    assert!(closed_line(Closed::HistoryOff, None, true).ends_with("its steps are not kept."));
}

#[test]
fn any_other_refusal_gets_the_generic_line() {
    assert_eq!(
        closed_line(Closed::Refused, None, false),
        "You can't open this run's steps."
    );
    assert_eq!(
        closed_line(Closed::Refused, None, true),
        "You can't open this run's steps. Its answer shows here when it ends."
    );
}
