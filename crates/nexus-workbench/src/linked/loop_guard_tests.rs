use super::Marks;
use crate::linked::Tree;

fn marks(pairs: &[(&str, i64)]) -> Marks {
    pairs.iter().map(|(id, seq)| ((*id).to_string(), *seq)).collect()
}

#[test]
fn a_wait_with_no_event_and_no_result_counts() {
    let mut tree = Tree::default();
    let seen = marks(&[("a", 4), ("b", 9)]);
    tree.count_wait("p", &seen, seen.clone(), false);
    tree.count_wait("p", &seen, seen.clone(), false);
    assert_eq!(tree.idle_waits["p"], 2);
}

#[test]
fn an_event_from_any_covered_child_starts_the_count_again() {
    let mut tree = Tree::default();
    let seen = marks(&[("a", 4), ("b", 9)]);
    tree.count_wait("p", &seen, seen.clone(), false);
    tree.count_wait("p", &seen, seen.clone(), false);
    tree.count_wait("p", &seen, marks(&[("a", 4), ("b", 10)]), false);
    assert_eq!(tree.idle_waits["p"], 0);
    assert_eq!(
        tree.marks["p"]["b"], 10,
        "the next wait compares with what this one saw"
    );
}

#[test]
fn a_result_starts_the_count_again() {
    let mut tree = Tree::default();
    let seen = marks(&[("a", 4)]);
    tree.count_wait("p", &seen, seen.clone(), false);
    tree.count_wait("p", &seen, seen.clone(), true);
    assert_eq!(tree.idle_waits["p"], 0);
}

#[test]
fn each_parent_counts_its_own_waits() {
    let mut tree = Tree::default();
    let seen = marks(&[("a", 4)]);
    tree.count_wait("p", &seen, seen.clone(), false);
    tree.count_wait("q", &seen, marks(&[("a", 5)]), false);
    assert_eq!((tree.idle_waits["p"], tree.idle_waits["q"]), (1, 0));
}
