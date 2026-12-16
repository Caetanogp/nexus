use super::{plan_body, plan_title};

#[test]
fn plans_read_by_their_heading() {
    assert_eq!(
        plan_title("\n# Plan: Add the dock\n\nSteps"),
        Some("Add the dock".into())
    );
    assert_eq!(plan_body("# Add the dock\n\n1. Read\n2. Write"), "1. Read\n2. Write");
    assert_eq!(plan_title(""), None);
}
