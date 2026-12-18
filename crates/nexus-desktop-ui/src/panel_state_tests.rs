use super::*;

const LIST: [Place; 5] = [Place::Model, Place::Model, Place::Model, Place::CantRun, Place::More];

fn view(in_use: Option<usize>) -> PanelView<'static> {
    PanelView { places: &LIST, in_use }
}

#[test]
fn opening_shows_the_model_in_use() {
    assert_eq!(step(4, PanelEvent::Opened, view(Some(2))), (2, None));
    assert_eq!(mode(2, view(Some(2))), PanelMode::InUse);
    // A model in use that the list doesn't hold: the first row.
    assert_eq!(step(4, PanelEvent::Opened, view(None)), (0, None));
}

#[test]
fn a_click_uses_the_model_and_keeps_the_panel_open() {
    assert_eq!(
        step(0, PanelEvent::Click(1), view(Some(0))),
        (1, Some(PanelEffect::Use(1)))
    );
    // On the model in use, nothing to do.
    assert_eq!(step(1, PanelEvent::Click(0), view(Some(0))), (0, None));
}

#[test]
fn a_click_on_an_agent_that_cant_run_shows_it_and_uses_nothing() {
    assert_eq!(step(0, PanelEvent::Click(3), view(Some(0))), (3, None));
    assert_eq!(mode(3, view(Some(0))), PanelMode::CantRun);
}

#[test]
fn more_models_browses() {
    assert_eq!(
        step(0, PanelEvent::Click(4), view(Some(0))),
        (0, Some(PanelEffect::Browse))
    );
    assert_eq!(
        step(4, PanelEvent::Enter, view(Some(0))),
        (4, Some(PanelEffect::Browse))
    );
}

#[test]
fn a_double_click_uses_and_closes() {
    assert_eq!(
        step(0, PanelEvent::DoubleClick(2), view(Some(0))),
        (2, Some(PanelEffect::UseAndClose(2)))
    );
    assert_eq!(
        step(0, PanelEvent::DoubleClick(0), view(Some(0))),
        (0, Some(PanelEffect::Close))
    );
    // Not on a model: as a click.
    assert_eq!(step(0, PanelEvent::DoubleClick(3), view(Some(0))), (3, None));
}

#[test]
fn the_arrows_preview_and_apply_nothing() {
    let (next, effect) = step(0, PanelEvent::Step { down: true }, view(Some(0)));
    assert_eq!((next, effect), (1, None));
    assert_eq!(mode(next, view(Some(0))), PanelMode::Preview);
    // They wrap.
    assert_eq!(step(0, PanelEvent::Step { down: false }, view(Some(0))), (4, None));
    assert_eq!(step(4, PanelEvent::Step { down: true }, view(Some(0))), (0, None));
    let empty = PanelView {
        places: &[],
        in_use: None,
    };
    assert_eq!(step(0, PanelEvent::Step { down: true }, empty), (0, None));
}

#[test]
fn enter_uses_the_shown_model_and_closes() {
    assert_eq!(
        step(1, PanelEvent::Enter, view(Some(0))),
        (1, Some(PanelEffect::UseAndClose(1)))
    );
    assert_eq!(step(0, PanelEvent::Enter, view(Some(0))), (0, Some(PanelEffect::Close)));
    assert_eq!(
        step(3, PanelEvent::Enter, view(Some(0))),
        (3, Some(PanelEffect::Fix(3)))
    );
}

#[test]
fn escape_goes_back_to_the_model_in_use_then_closes() {
    assert_eq!(step(2, PanelEvent::Escape, view(Some(0))), (0, None));
    assert_eq!(step(3, PanelEvent::Escape, view(Some(0))), (0, None));
    assert_eq!(
        step(0, PanelEvent::Escape, view(Some(0))),
        (0, Some(PanelEffect::Close))
    );
    assert_eq!(step(2, PanelEvent::Escape, view(None)), (2, Some(PanelEffect::Close)));
}

#[test]
fn a_search_keeps_the_model_in_use_when_it_matches() {
    assert_eq!(step(0, PanelEvent::Searched, view(Some(2))), (2, None));
    assert_eq!(step(2, PanelEvent::Searched, view(None)), (0, None));
}

#[test]
fn use_in_the_pane_uses_a_previewed_model_only() {
    assert_eq!(
        step(1, PanelEvent::UseShown, view(Some(0))),
        (1, Some(PanelEffect::Use(1)))
    );
    assert_eq!(step(0, PanelEvent::UseShown, view(Some(0))), (0, None));
    assert_eq!(step(3, PanelEvent::UseShown, view(Some(0))), (3, None));
}

#[test]
fn enter_on_a_search_that_matches_nothing_keeps_the_panel_open() {
    let empty = PanelView {
        places: &[],
        in_use: None,
    };
    assert_eq!(step(0, PanelEvent::Enter, empty), (0, None));
}
