//! The CEF an install carries, as its `cef-version.txt` lists it: the first line is the id, `<CEF version>+<sha256 of
//! the lines that follow>`; each later line is one CEF file, `<sha256>  <path>`, with the path relative to the folder
//! the list is in, `/`-separated, in byte order. The feed names the CEF a thin package needs by this id
//! (`manifest::Thin::cef`): a thin package is installed only over a CEF with the same id, and only after each file it
//! reuses matches its hash.
use std::io::Read;
use std::path::{Component, Path};

use sha2::{Digest, Sha256};

/// The list's name, beside the binary.
pub const FILE: &str = "cef-version.txt";

/// The largest list this reads. CEF has a few hundred files.
const MAX_BYTES: u64 = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Files {
    id: String,
    /// Each file's path and sha256, in hex.
    files: Vec<(String, String)>,
}

impl Files {
    /// Read a list. Its id must match the lines it lists, and each path must stay inside the folder.
    pub fn parse(text: &str) -> Result<Self, String> {
        let (id, rest) = text.split_once('\n').ok_or("The CEF list is empty.")?;
        let (version, hash) = id.split_once('+').ok_or("The CEF list has no id.")?;
        if version.is_empty() || !is_sha256(hash) {
            return Err("The CEF list's id is malformed.".into());
        }
        if hex(&Sha256::digest(rest.as_bytes())) != hash {
            return Err("The CEF list does not match its id.".into());
        }
        let mut files: Vec<(String, String)> = Vec::new();
        for line in rest.lines() {
            let (hash, path) = line.split_once("  ").ok_or("A line of the CEF list is malformed.")?;
            if !is_sha256(hash) || !inside(path) {
                return Err(format!("The CEF list's line for {path} is malformed."));
            }
            if files.last().is_some_and(|(last, _)| last.as_str() >= path) {
                return Err("The CEF list is out of order.".into());
            }
            files.push((path.to_string(), hash.to_string()));
        }
        if files.is_empty() {
            return Err("The CEF list names no files.".into());
        }
        Ok(Files {
            id: id.to_string(),
            files,
        })
    }

    /// The list in `dir`, `None` when there is none: a package from before thin updates.
    pub fn read(dir: &Path) -> Result<Option<Self>, String> {
        let file = match std::fs::File::open(dir.join(FILE)) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("Couldn't read the CEF list: {error}.")),
        };
        let mut text = String::new();
        file.take(MAX_BYTES + 1)
            .read_to_string(&mut text)
            .map_err(|error| format!("Couldn't read the CEF list: {error}."))?;
        if text.len() as u64 > MAX_BYTES {
            return Err("The CEF list is too large.".into());
        }
        Self::parse(&text).map(Some)
    }

    /// `<CEF version>+<sha256 of the file list>`, as the feed names it.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Each listed file's path, relative to the list's folder.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.iter().map(|(path, _)| path.as_str())
    }

    /// Whether each listed file in `dir` has its hash. The first file that is missing or differs is the error.
    pub fn verify(&self, dir: &Path) -> Result<(), String> {
        for (path, expected) in &self.files {
            let actual = hash_file(&dir.join(path)).map_err(|error| format!("Couldn't read {path}: {error}."))?;
            if actual != *expected {
                return Err(format!("{path} does not match the CEF list."));
            }
        }
        Ok(())
    }
}

/// The list for the files at `paths` in `dir`, as packaging writes it: for a package's own tests and checks.
pub fn list(dir: &Path, version: &str, paths: &[&str]) -> std::io::Result<String> {
    let mut paths = paths.to_vec();
    paths.sort_unstable();
    let mut lines = String::new();
    for path in paths {
        lines.push_str(&format!("{}  {path}\n", hash_file(&dir.join(path))?));
    }
    Ok(format!("{version}+{}\n{lines}", hex(&Sha256::digest(lines.as_bytes()))))
}

/// Fill `into`, an unpacked thin package, with the CEF of the install at `from`. Both lists must name the same CEF.
/// Each file is hard-linked, or copied where a link fails, then every file is checked against its hash: a file that
/// is missing, damaged or changed in the running install fails the graft, never the installed update.
pub fn graft(from: &Path, into: &Path) -> Result<(), String> {
    let wanted = Files::read(into)?.ok_or("The update has no CEF list.")?;
    let installed = Files::read(from)?.ok_or("This copy has no CEF list.")?;
    if wanted.id() != installed.id() {
        return Err(format!(
            "The update needs CEF {}, and this copy has {}.",
            wanted.id(),
            installed.id()
        ));
    }
    for path in wanted.paths() {
        let (source, target) = (from.join(path), into.join(path));
        if target.symlink_metadata().is_ok() {
            return Err(format!("The update already has {path}."));
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("Couldn't make the folder for {path}: {error}."))?;
        }
        if std::fs::hard_link(&source, &target).is_err() {
            std::fs::copy(&source, &target).map_err(|error| format!("Couldn't copy {path}: {error}."))?;
        }
    }
    wanted.verify(into)
}

/// A relative path with only normal parts: no root, drive, `..` or `.`, and `/` as its only separator.
fn inside(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\\')
        && path.split('/').all(|part| !part.is_empty())
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn hash_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 16];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(hex(&hasher.finalize()));
        }
        hasher.update(&buffer[..read]);
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests;
