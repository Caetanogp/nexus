use super::*;
use crate::minimap::{layout_ticks, window_ticks};

#[test]
fn a_row_counts_its_items_and_the_fraction_through_them() {
    // Rows start at items 0, 2 and 5; the list's rows end at 7.
    let items = [0, 2, 5];
    assert_eq!(row_at(&items, 7, 0, 0.), 0.);
    assert_eq!(row_at(&items, 7, 1, 0.), 0.5);
    // Row 1 spans items 2 to 4: halfway through item 3 is halfway through the row.
    assert_eq!(row_at(&items, 7, 3, 0.5), 1.5);
    assert_eq!(row_at(&items, 7, 6, 1.), 3.);
    // The tail counts as the last row's end.
    assert_eq!(row_at(&items, 7, 9, 0.5), 3.);
}

#[test]
fn the_position_moves_smoothly_between_ticks() {
    let ticks = layout_ticks(&[true, false, true, false], 30.);
    assert_eq!(span_y(&ticks, 0.), 0.);
    assert_eq!(span_y(&ticks, 1.5), 15.);
    assert_eq!(span_y(&ticks, 3.), 30.);
    // Past the last tick, at the ticks' pitch.
    assert_eq!(span_y(&ticks, 3.5), 35.);
    // Each small scroll moves it a small step: no jump from one message to the next.
    let steps: Vec<f32> = (0..=30).map(|i| span_y(&ticks, i as f32 / 10.)).collect();
    assert!(steps.windows(2).all(|pair| (pair[1] - pair[0] - 1.).abs() < 1e-4));
}

#[test]
fn a_window_holds_rows_past_its_ends_at_its_ends() {
    let users = vec![true; 40];
    let ticks = window_ticks(&users, 10, 5);
    assert_eq!(span_y(&ticks, 2.), 0.);
    assert_eq!(span_y(&ticks, 12.5), 25.);
    assert_eq!(span_y(&ticks, 30.), 50.);
}

#[test]
fn the_pill_covers_the_top_dot_and_stays_on_the_rail() {
    let ticks = layout_ticks(&[true, true, true, true], 30.);
    let (top, height) = pill(&ticks, (1., 2.5), 30.);
    assert_eq!(top, 10. - PILL_PAD);
    assert_eq!(top + height, 25. + PILL_PAD / 2.);
    let (top, height) = pill(&ticks, (3.2, 4.), 30.);
    assert!(top + height <= 30. + PILL_PAD);
    assert!(height >= PILL_MIN);
}
