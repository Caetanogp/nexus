//! The Context fact's rules: how full the context is, and the slices of what fills it. No UI here (`facts.rs` draws).
use nexus_workbench::context_breakdown::Part;

/// From this share of the window, the context is near its limit: its share and its gauge turn the warning amber.
pub(super) const NEAR_FULL: f32 = 0.8;

/// A slice's color: the fixed overhead is grey, the rest take the route hues, which are for data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Hue {
    Overhead,
    Route(usize),
}

/// One part of the used context, as the bar and its legend show it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Slice {
    pub label: String,
    pub tokens: u64,
    /// Of the tokens used, 0 to 1.
    pub share: f32,
    pub hue: Hue,
}

/// How full the window is, 0 to 1.
pub(super) fn fullness(used: u64, window: u64) -> f32 {
    if window == 0 {
        return 0.;
    }
    (used as f64 / window as f64).clamp(0., 1.) as f32
}

pub(super) fn near_full(fullness: f32) -> bool {
    fullness >= NEAR_FULL
}

/// The parts as slices, biggest first; empty parts drop. `Estimate::parts` puts the fixed overhead (system prompt,
/// tools and memory) last: it is grey, and the others take route hues 1, 2, 3… in their order by size.
pub(super) fn slices(parts: Vec<Part>) -> Vec<Slice> {
    let overhead = parts.len().saturating_sub(1);
    let used: u64 = parts.iter().map(|part| part.tokens).sum();
    let mut parts: Vec<(bool, Part)> = parts
        .into_iter()
        .enumerate()
        .map(|(index, part)| (index == overhead, part))
        .filter(|(_, part)| part.tokens > 0)
        .collect();
    parts.sort_by(|a, b| b.1.tokens.cmp(&a.1.tokens));
    let mut route = 0;
    parts
        .into_iter()
        .map(|(is_overhead, part)| Slice {
            share: if used == 0 {
                0.
            } else {
                (part.tokens as f64 / used as f64) as f32
            },
            hue: if is_overhead {
                Hue::Overhead
            } else {
                route += 1;
                Hue::Route(route)
            },
            label: part.label,
            tokens: part.tokens,
        })
        .collect()
}

#[cfg(test)]
#[path = "context_fold_tests.rs"]
mod tests;
