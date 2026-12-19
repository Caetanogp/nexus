use super::*;
use core::prelude::v1::test;

#[test]
fn reasoning_lists_default_first_then_the_models_levels() {
    let choices = reasoning_choices("side-effort", &[(1, "Low"), (3, "High")], |level| match level {
        1 => "low",
        _ => "high",
    });
    let read: Vec<_> = choices
        .iter()
        .map(|(id, level, name)| (id.to_string(), *level, *name))
        .collect();
    assert_eq!(
        read,
        [
            ("side-effort-default".to_string(), None, "Default"),
            ("side-effort-low".to_string(), Some(1), "Low"),
            ("side-effort-high".to_string(), Some(3), "High"),
        ]
    );
}
