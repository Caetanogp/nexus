use super::{Hue, fullness, near_full, slices};
use nexus_workbench::context_breakdown::Part;

fn part(label: &str, tokens: u64) -> Part {
    Part {
        label: label.into(),
        tokens,
    }
}

/// The session in the design: what `Estimate::parts` returns, overhead last.
fn session() -> Vec<Part> {
    vec![
        part("Messages", 2_800),
        part("Tool calls and results", 21_900),
        part("Nexus App", 3_000),
        part("Nexus Browser", 735),
        part("Nexus", 257),
        part("System prompt, tools and memory", 91_400),
    ]
}

#[test]
fn slices_go_biggest_first_with_the_overhead_grey() {
    let shown = slices(session());
    let labels: Vec<_> = shown.iter().map(|slice| slice.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "System prompt, tools and memory",
            "Tool calls and results",
            "Nexus App",
            "Messages",
            "Nexus Browser",
            "Nexus",
        ]
    );
    assert_eq!(shown[0].hue, Hue::Overhead);
    let routes: Vec<_> = shown[1..].iter().map(|slice| slice.hue).collect();
    assert_eq!(routes, [1, 2, 3, 4, 5].map(Hue::Route));
}

#[test]
fn shares_are_of_the_tokens_used_and_add_up_to_all_of_them() {
    let shown = slices(session());
    let sum: f32 = shown.iter().map(|slice| slice.share).sum();
    assert!((sum - 1.).abs() < 1e-4, "{sum}");
    assert!((shown[0].share - 91_400. / 120_092.).abs() < 1e-4);
}

#[test]
fn empty_parts_take_no_slice() {
    let shown = slices(vec![part("Messages", 0), part("System prompt, tools and memory", 10)]);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].hue, Hue::Overhead);
    assert!(slices(vec![]).is_empty());
}

#[test]
fn the_context_is_near_full_from_eighty_percent() {
    assert!(!near_full(fullness(120_000, 1_000_000)));
    assert!(!near_full(fullness(159_999, 200_000)));
    assert!(near_full(fullness(160_000, 200_000)));
    assert_eq!(fullness(10, 0), 0.);
    assert_eq!(fullness(300, 200), 1.);
}
