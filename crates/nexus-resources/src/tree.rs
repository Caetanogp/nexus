//! Processes by parent, for stopping one command and what it started (the session sheet's Stop on a command).

use std::collections::{HashMap, HashSet};

/// Every process's parent, by pid. An error where there is no process table (not Linux).
pub fn parents() -> std::io::Result<HashMap<u32, u32>> {
    Ok(crate::procfs::processes(|_| false)?
        .into_iter()
        .map(|process| (process.pid, process.ppid))
        .collect())
}

/// `pid` and every process below it, each once, the deepest first: the order to stop them in, so none is left without
/// its parent while running. A loop in the map stops the walk.
pub fn below(pid: u32, parents: &HashMap<u32, u32>) -> Vec<u32> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for (&child, &parent) in parents {
        children.entry(parent).or_default().push(child);
    }
    let mut seen = HashSet::from([pid]);
    let mut order = vec![pid];
    let mut at = 0;
    while at < order.len() {
        let mut next: Vec<u32> = children.get(&order[at]).cloned().unwrap_or_default();
        next.sort_unstable();
        for child in next {
            if seen.insert(child) {
                order.push(child);
            }
        }
        at += 1;
    }
    order.reverse();
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn below_lists_the_tree_deepest_first_and_leaves_the_rest() {
        // 1 ─ 10 ─ 11 ─ 12, 10 ─ 13; 20 is apart.
        let parents = HashMap::from([(10, 1), (11, 10), (12, 11), (13, 10), (20, 1)]);
        assert_eq!(below(10, &parents), vec![12, 13, 11, 10]);
        assert_eq!(below(12, &parents), vec![12]);
    }

    #[test]
    fn a_loop_is_walked_once() {
        let parents = HashMap::from([(10, 11), (11, 10)]);
        assert_eq!(below(10, &parents), vec![11, 10]);
    }
}
