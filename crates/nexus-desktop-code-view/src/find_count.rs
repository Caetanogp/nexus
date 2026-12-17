//! Find's count over the open session: every part's matches, each part's count kept while its text and the query are
//! as they were. The app counts on the background executor when a pass would read too much (`Counted::Later`).

use std::collections::HashMap;

use nexus_desktop_sessions::transcript_reading::place_in_focus;

use crate::find::{CacheKey, FindMatch, Part, find_parts, focused_parts, matches_by, part_counts};
use crate::view::CodeView;

/// What a pass over the transcript did: counted every part, or left texts to count on the background executor.
pub enum Counted {
    Done,
    Later(Vec<(CacheKey, String)>),
}

/// Count the matches again, reusing each part's count while its text and the query are as they were.
pub fn update_matches(view: &mut CodeView) {
    count_matches(view, usize::MAX);
}

/// Count the matches again, reusing each part's count while its text and the query are as they were. When the texts not
/// counted before pass `limit` bytes, nothing changes and they are returned to count elsewhere.
pub fn count_matches(view: &mut CodeView, limit: usize) -> Counted {
    let shifted = view.shifted as isize;
    // In a sub-agent's view, find reads only what shows there.
    let open = &view.open_agents;
    let focus = view.focus.as_deref();
    let mut parts: Vec<(usize, Part, &str, CacheKey)> = Vec::new();
    for (ix, block) in view.blocks.iter().enumerate() {
        let found = match focus {
            Some(focus) => focused_parts(
                block,
                place_in_focus(block, Some(focus), |call| open.get(call).copied().unwrap_or(false)),
            ),
            None => find_parts(block),
        };
        let mut nth: HashMap<Part, u8> = HashMap::new();
        for (part, text) in found {
            let which = nth.entry(part).or_insert(0);
            parts.push((ix, part, text, (ix as isize - shifted, part, *which)));
            *which = which.saturating_add(1);
        }
    }
    let find = &mut view.find;
    let cached = |key: &CacheKey, text: &str| {
        find.cache
            .get(key)
            .filter(|(length, _)| *length == text.len())
            .map(|(_, count)| *count)
    };
    let unread: usize = parts
        .iter()
        .filter(|(_, _, text, key)| cached(key, text).is_none())
        .map(|(_, _, text, _)| text.len())
        .sum();
    if unread > limit {
        let texts = parts
            .iter()
            .filter(|(_, _, text, key)| cached(key, text).is_none())
            .map(|(_, _, text, key)| (*key, text.to_string()))
            .collect();
        return Counted::Later(texts);
    }
    let mut cache = HashMap::new();
    let mut counted = Vec::with_capacity(parts.len());
    for (_, _, text, key) in &parts {
        let count = cached(key, text).unwrap_or_else(|| find.compiled.ranges(text).len());
        cache.insert(*key, (text.len(), count));
        counted.push(count);
    }
    // `matches_by` asks for each part's count once, in order.
    let mut counted = counted.into_iter();
    let all = matches_by(
        parts.iter().map(|(ix, part, text, _)| (*ix, *part, *text)),
        |_, _, _| counted.next().unwrap_or(0),
    );
    find.counts = part_counts(&all);
    let scope = find.scope;
    let matches: Vec<FindMatch> = all.into_iter().filter(|found| scope.holds(found.part)).collect();
    let mut per_block = HashMap::new();
    for found in &matches {
        *per_block.entry((found.block, found.part)).or_insert(0) += 1;
    }
    find.matches = matches;
    find.per_block = per_block;
    find.cache = cache;
    Counted::Done
}
