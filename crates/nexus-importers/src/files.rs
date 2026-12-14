//! Reading the tools' files: bounded, sorted, and quiet about anything missing or unreadable.

use std::path::{Path, PathBuf};

/// The most text one file may hold: a Nexus skill's bound.
pub const MAX_BYTES: u64 = 1024 * 1024;

/// How deep a folder of commands or rules is walked.
const MAX_DEPTH: usize = 4;

/// The file's text, or None when it is missing, too large, or not UTF-8.
pub fn text(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// Text that has something in it besides whitespace.
pub fn nonblank(path: &Path) -> Option<String> {
    text(path).filter(|text| !text.trim().is_empty())
}

/// The folder's entries that are folders, sorted by name.
pub fn folders(dir: &Path) -> Vec<PathBuf> {
    entries(dir).into_iter().filter(|path| path.is_dir()).collect()
}

/// Files under `dir` whose extension is one of `extensions`, sorted, down to a few levels.
pub fn files_with(dir: &Path, extensions: &[&str]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    walk(dir, extensions, 0, &mut out);
    out.sort();
    out
}

fn walk(dir: &Path, extensions: &[&str], depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH {
        return;
    }
    for path in entries(dir) {
        if path.is_dir() {
            walk(&path, extensions, depth + 1, out);
        } else if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| extensions.contains(&ext))
        {
            out.push(path);
        }
    }
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = read.filter_map(|entry| entry.ok().map(|entry| entry.path())).collect();
    paths.sort();
    paths
}

/// A Markdown file's front matter (`key: value` lines between `---` fences) and its body. Only flat keys are read;
/// a list or a nested map's lines are skipped.
pub fn front_matter(text: &str) -> (Vec<(String, String)>, &str) {
    let rest = match text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) {
        Some(rest) => rest,
        None => return (Vec::new(), text),
    };
    let Some(end) = rest.find("\n---") else {
        return (Vec::new(), text);
    };
    let head = &rest[..end];
    let after = &rest[end + 4..];
    let body = after.split_once('\n').map_or("", |(_, body)| body);
    let pairs = head
        .lines()
        .filter(|line| !line.starts_with([' ', '\t', '-']))
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim().to_string(), unquote(value.trim()).to_string()))
        .collect();
    (pairs, body)
}

fn unquote(value: &str) -> &str {
    for quote in ['"', '\''] {
        if let Some(inner) = value.strip_prefix(quote).and_then(|v| v.strip_suffix(quote)) {
            return inner;
        }
    }
    value
}

/// The value of `key` in front matter pairs.
pub fn get<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
        .filter(|value| !value.is_empty())
}
