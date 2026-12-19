//! `list_sessions`' `pull_request`: the sessions that hold one pull request, its owner first. The owner is the session
//! whose agent created it (`ThreadSummary::created_pulls`); the sessions that attached it follow. Live sessions come
//! before archived ones, and an archived creator's live handoff successor owns the pull request in its place.

use std::cmp::Reverse;
use std::collections::HashMap;

use nexus_workbench::event::ThreadSummary;
use nexus_workbench::pull_link::{pull_number, repo_of_pull};

/// A pull request as its repository (`owner/name`, lower-cased) and its number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullKey {
    repo: String,
    number: u64,
}

/// The pull request `text` names: its link, or `owner/name#N`. None for anything else, a bare number too: it names no
/// repository.
pub fn pull_key(text: &str) -> Option<PullKey> {
    let text = text.trim();
    if let Some(repo) = repo_of_pull(text) {
        return Some(PullKey {
            repo,
            number: pull_number(text, None)?,
        });
    }
    let (repo, number) = text.rsplit_once('#')?;
    let number = number.parse::<u64>().ok().filter(|number| *number > 0)?;
    let parts: Vec<&str> = repo.split('/').collect();
    let plain = |part: &&str| !part.is_empty() && !part.chars().any(char::is_whitespace);
    (parts.len() >= 2 && parts.iter().all(plain)).then(|| PullKey {
        repo: repo.to_lowercase(),
        number,
    })
}

/// How a session holds the pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Its agent created it.
    Creator,
    /// It took over, by handoff, from an archived session whose agent created it.
    Successor,
    /// It attached it, or found it on its branch.
    Attacher,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Creator => "creator",
            Role::Successor => "successor",
            Role::Attacher => "attacher",
        }
    }
}

/// The sessions in `threads` that hold `key`, side chats left out: the owner (creator or successor) first, then the
/// attachers; live before archived within each, then newest first.
pub fn holders(threads: &[ThreadSummary], key: &PullKey) -> Vec<(ThreadSummary, Role)> {
    let names = |urls: &[&str]| urls.iter().any(|url| pull_key(url).as_ref() == Some(key));
    let mut roles: HashMap<&str, Role> = HashMap::new();
    for thread in threads.iter().filter(|thread| !thread.side_chat) {
        let created: Vec<&str> = thread.created_pulls().iter().map(String::as_str).collect();
        if names(&created) {
            roles.insert(&thread.id, Role::Creator);
        } else if names(&thread.pulls()) {
            roles.insert(&thread.id, Role::Attacher);
        }
    }
    // An archived creator's live successor owns it, even when an older handoff did not copy the link.
    let archived_creators: Vec<&str> = threads
        .iter()
        .filter(|thread| thread.archived && roles.get(thread.id.as_str()) == Some(&Role::Creator))
        .map(|thread| thread.id.as_str())
        .collect();
    for creator in archived_creators {
        let mut at = creator;
        // A chain of handoffs is at most every session long.
        for _ in 0..threads.len() {
            let next = threads
                .iter()
                .find(|thread| thread.handoff_from.as_ref().is_some_and(|from| from.thread_id == at));
            let Some(next) = next else { break };
            if !next.archived {
                let role = roles.entry(&next.id).or_insert(Role::Successor);
                if *role == Role::Attacher {
                    *role = Role::Successor;
                }
                break;
            }
            at = &next.id;
        }
    }
    let mut held: Vec<(ThreadSummary, Role)> = threads
        .iter()
        .filter_map(|thread| roles.get(thread.id.as_str()).map(|role| (thread.clone(), *role)))
        .collect();
    held.sort_by_key(|(thread, role)| (*role == Role::Attacher, thread.archived, Reverse(thread.updated_at)));
    held
}

#[cfg(test)]
#[path = "pull_owner_tests.rs"]
mod tests;
