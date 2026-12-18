use super::*;
use crate::event::Usage;

fn catalog(prices: &[(&str, (f64, f64))]) -> Catalog {
    Catalog {
        prices: prices.iter().map(|(id, price)| (id.to_string(), *price)).collect(),
        ids: HashMap::new(),
    }
}

fn usage(input: u64, output: u64, cache_read: u64, cache_write: u64) -> Usage {
    Usage {
        input_tokens: input,
        output_tokens: output,
        cache_read_tokens: cache_read,
        cache_write_tokens: cache_write,
        cache_writes: None,
    }
}

#[test]
fn a_dated_model_takes_the_longest_priced_id_it_starts_with() {
    let catalog = catalog(&[("claude-sonnet", (1.0, 1.0)), ("claude-sonnet-4-5", (3.0, 15.0))]);
    let call = usage(1_000_000, 0, 0, 0);
    assert_eq!(catalog.price("anthropic/claude-sonnet-4.5-20250929", &call), Some(3.0));
    assert_eq!(catalog.price("gpt-5", &call), None);
}

#[test]
fn cache_reads_cost_a_tenth_and_writes_a_quarter_more() {
    let catalog = catalog(&[("m", (10.0, 20.0))]);
    let price = catalog
        .price("m", &usage(1_000_000, 1_000_000, 1_000_000, 1_000_000))
        .expect("m has a price");
    assert!((price - (10.0 * 2.35 + 20.0)).abs() < 1e-9, "{price}");
}

#[test]
fn the_top_price_takes_the_highest_input_and_output_of_different_models() {
    let catalog = catalog(&[("cheap-in", (1.0, 30.0)), ("cheap-out", (5.0, 2.0))]);
    assert_eq!(catalog.top_price(&usage(1_000_000, 1_000_000, 0, 0)), Some(35.0));
    assert_eq!(Catalog::default().top_price(&usage(1, 1, 0, 0)), None);
}
