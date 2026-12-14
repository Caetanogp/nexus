use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use super::{git_dir, git_untrimmed, output_within, project_top};
use crate::{output_files::MAX_TEXT, process};

#[derive(Debug, PartialEq, Eq)]
pub struct Commit {
    pub id: String,
    pub author: String,
    pub time: i64,
    pub summary: String,
}

#[derive(Default)]
pub struct Baseline {
    pub tracked: bool,
    pub text: String,
    pub commits: Vec<Option<Arc<Commit>>>,
}

pub struct File {
    root: PathBuf,
    path: String,
}

const LOCAL_READS: &[(&str, &str)] = &[("GIT_NO_LAZY_FETCH", "1")];

impl File {
    /// Discover the repository that owns the canonical path of an open file.
    pub fn open(path: &Path) -> Option<Self> {
        let root = project_top(path.parent()?)?;
        let path = path.strip_prefix(&root).ok()?.to_str()?.to_owned();
        #[cfg(windows)]
        let path = path.replace('\\', "/");
        Some(Self { root, path })
    }

    /// In a linked worktree, HEAD is local and branch refs may be in the shared Git directory.
    pub fn metadata_dirs(&self) -> Option<(PathBuf, PathBuf)> {
        let worktree = git_dir(&self.root)?.canonicalize().ok()?;
        let common = std::fs::read_to_string(worktree.join("commondir"))
            .ok()
            .and_then(|path| worktree.join(path.trim()).canonicalize().ok())
            .unwrap_or_else(|| worktree.clone());
        Some((worktree, common))
    }

    pub fn head(&self) -> Result<Option<String>, String> {
        match self.git(&["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]) {
            Ok(id) if is_hash(id.trim()) => Ok(Some(id.trim().to_owned())),
            Err(error) if error.is_empty() => Ok(None),
            Err(error) => Err(error),
            Ok(_) => Err("Git returned an invalid HEAD revision.".into()),
        }
    }

    pub fn ignored(&self) -> bool {
        self.git(&["--literal-pathspecs", "check-ignore", "--quiet", "--", &self.path])
            .is_ok()
    }

    /// Read the file and its blame at the same immutable revision. An absent path is an empty
    /// baseline. A historical binary, a file beyond the preview limit or a read error has no baseline.
    pub fn baseline(&self, head: Option<&str>) -> Option<Baseline> {
        let Some(head) = head else {
            return Some(Baseline::default());
        };
        let entry = self
            .git(&["--literal-pathspecs", "ls-tree", "-z", head, "--", &self.path])
            .ok()?;
        if entry.is_empty() {
            return Some(Baseline::default());
        }
        let (info, _) = entry.split_once('\t')?;
        let mut fields = info.split_ascii_whitespace();
        let mode = fields.next()?;
        let kind = fields.next()?;
        let blob = fields.next()?;
        if !mode.starts_with("100") || kind != "blob" || !is_hash(blob) {
            return None;
        }
        let size: u64 = self.git(&["cat-file", "-s", blob]).ok()?.trim().parse().ok()?;
        if size > MAX_TEXT {
            return None;
        }
        let text = self.git(&["cat-file", "blob", blob]).ok()?;
        if text.contains('\0') {
            return None;
        }
        let mut commits = vec![None; text.split_inclusive('\n').count()];
        if !commits.is_empty()
            && let Some(blame) = self.blame(head)
        {
            read_blame(&blame, &mut commits);
        }
        Some(Baseline {
            tracked: true,
            text,
            commits,
        })
    }

    fn git(&self, args: &[&str]) -> Result<String, String> {
        git_untrimmed(&self.root, args, LOCAL_READS)
    }

    fn blame(&self, head: &str) -> Option<String> {
        let mut command = process::command("git");
        command
            .arg("-C")
            .arg(&self.root)
            .args([
                "--literal-pathspecs",
                "blame",
                "--incremental",
                "--no-textconv",
                head,
                "--",
                &self.path,
            ])
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .envs(LOCAL_READS.iter().copied());
        let output = output_within(command, Duration::from_secs(5)).ok()??;
        output.success.then_some(output.stdout)
    }
}

fn is_hash(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn read_blame(output: &str, lines: &mut [Option<Arc<Commit>>]) {
    let mut commits = HashMap::new();
    let mut output = output.lines();
    while let Some(header) = output.next() {
        let mut fields = header.split_ascii_whitespace();
        let Some(id) = fields.next().filter(|id| is_hash(id)) else {
            continue;
        };
        let mut range = fields.skip(1);
        let Some((start, count)) = range
            .next()
            .and_then(|line| line.parse::<usize>().ok()?.checked_sub(1))
            .zip(range.next().and_then(|len| len.parse::<usize>().ok()))
        else {
            continue;
        };
        // Incremental blame emits a commit's metadata only for its first span. Spans arrive out of order.
        let mut author = "";
        let mut time = 0;
        let mut summary = "";
        for field in output.by_ref() {
            if field.starts_with("filename ") {
                let commit = commits.entry(id).or_insert_with(|| {
                    Arc::new(Commit {
                        id: id.into(),
                        author: author.into(),
                        time,
                        summary: summary.into(),
                    })
                });
                if let Some(span) = lines.get_mut(start..start.saturating_add(count)) {
                    span.fill(Some(commit.clone()));
                }
                break;
            }
            if let Some(value) = field.strip_prefix("author ") {
                author = value;
            } else if let Some(value) = field.strip_prefix("author-time ") {
                time = value.parse().unwrap_or_default();
            } else if let Some(value) = field.strip_prefix("summary ") {
                summary = value;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incremental_blame_uses_metadata_from_a_previous_span_of_the_same_commit() {
        let id = "0123456789012345678901234567890123456789012345678901234567890123";
        let output = format!(
            "{id} 3 3 1\nauthor Jane Doe\nauthor-time 1700000000\nsummary Change the parser\nfilename a.rs\n{id} 1 1 1\nfilename a.rs\n"
        );
        let mut commits = vec![None; 3];
        read_blame(&output, &mut commits);
        let first = commits[0].as_ref().expect("first line");
        let last = commits[2].as_ref().expect("last line");
        assert!(Arc::ptr_eq(first, last));
        assert_eq!(first.time, 1_700_000_000);
        assert_eq!(first.author, "Jane Doe");
        assert_eq!(first.summary, "Change the parser");
        assert!(commits[1].is_none());
    }
}
