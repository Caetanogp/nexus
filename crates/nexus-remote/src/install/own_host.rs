//! The host a keyless build brings with it: a static Linux `nexus-host` beside the app's own executable.
//!
//! A person's own build of the app (the gpui-dev "Nexus (dev)" build) carries host changes that no release has yet.
//! Without this, it installs the published host of its version on every machine, and those changes never run there.
//!
//! Why this is safe: only a keyless build (no updater key compiled in) takes the file beside it. Every shipped build has
//! the key, so it never reads that file and still installs only signed releases. A keyless build already skips the
//! host's signature check ([`super::Source::Release`]), and only a person's own local build is keyless. Whoever can
//! write beside that build's executable can already replace the app itself.

use std::io::Read;
use std::path::{Path, PathBuf};

/// The host's file name beside the app's executable.
pub const FILE: &str = "nexus-host";

/// The local host an app installs, or None for the release. In order: `development` (`NEXUS_HOST_BINARY`, read in
/// debug builds only), then, in a keyless build only (`pubkey` None), the host `beside` finds. `beside` runs only
/// when needed, so a build with a key reads no file.
pub fn local_host(
    development: Option<PathBuf>,
    pubkey: Option<&str>,
    beside: impl FnOnce() -> Option<PathBuf>,
) -> Option<PathBuf> {
    development.or_else(|| if pubkey.is_none() { beside() } else { None })
}

/// The `nexus-host` in `dir` when it is a static Linux build: one that runs on any Linux machine. A host built for
/// this computer's own C library (or for macOS) would not start on a cloud machine, so the release serves instead.
pub fn beside(dir: &Path) -> Option<PathBuf> {
    let path = dir.join(FILE);
    let mut head = Vec::new();
    std::fs::File::open(&path)
        .ok()?
        .take(HEAD as u64)
        .read_to_end(&mut head)
        .ok()?;
    is_static_elf(&head).then_some(path)
}

/// The executable's folder of this process, resolved: gpui-dev's `current` is a link to a build folder.
pub fn own_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    exe.parent().map(Path::to_path_buf)
}

/// How much of the file [`is_static_elf`] reads: the ELF header and its program headers sit at the start.
const HEAD: usize = 4096;

/// Whether `head` starts a 64-bit little-endian ELF executable with no interpreter (`PT_INTERP`): a static build.
pub fn is_static_elf(head: &[u8]) -> bool {
    const PT_INTERP: u32 = 3;
    let u16_at = |at: usize| head.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_at = |at: usize| {
        head.get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let u64_at = |at: usize| {
        head.get(at..at + 8)
            .and_then(|b| <[u8; 8]>::try_from(b).ok())
            .map(u64::from_le_bytes)
    };
    // The magic, 64-bit (class 2), little-endian (data 1).
    if !head.starts_with(b"\x7fELF") || head.get(4) != Some(&2) || head.get(5) != Some(&1) {
        return false;
    }
    // e_type: an executable (2) or a static position-independent one (3).
    if !matches!(u16_at(16), Some(2 | 3)) {
        return false;
    }
    let (Some(phoff), Some(size), Some(count)) = (u64_at(32), u16_at(54), u16_at(56)) else {
        return false;
    };
    let (Ok(phoff), size, count) = (usize::try_from(phoff), usize::from(size), usize::from(count)) else {
        return false;
    };
    if count == 0 || size < 4 {
        return false;
    }
    (0..count).all(|i| {
        let kind = phoff.checked_add(i.saturating_mul(size)).and_then(&u32_at);
        kind.is_some_and(|kind| kind != PT_INTERP)
    })
}

#[cfg(test)]
#[path = "own_host_tests.rs"]
mod tests;
