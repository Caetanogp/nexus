use super::*;

/// A 64-bit little-endian ELF header of type `kind`, with one program header per entry of `segments`.
fn elf(kind: u16, segments: &[u32]) -> Vec<u8> {
    let mut head = vec![0u8; 64];
    head[..4].copy_from_slice(b"\x7fELF");
    head[4] = 2;
    head[5] = 1;
    head[16..18].copy_from_slice(&kind.to_le_bytes());
    head[32..40].copy_from_slice(&64u64.to_le_bytes());
    head[54..56].copy_from_slice(&56u16.to_le_bytes());
    head[56..58].copy_from_slice(&(segments.len() as u16).to_le_bytes());
    for segment in segments {
        let mut header = vec![0u8; 56];
        header[..4].copy_from_slice(&segment.to_le_bytes());
        head.extend(header);
    }
    head
}

const LOAD: u32 = 1;
const INTERP: u32 = 3;

#[test]
fn only_a_static_elf_counts() {
    assert!(is_static_elf(&elf(2, &[LOAD, LOAD])), "a static executable");
    assert!(
        is_static_elf(&elf(3, &[LOAD])),
        "a static position-independent executable"
    );
    assert!(
        !is_static_elf(&elf(3, &[LOAD, INTERP])),
        "a dynamic one needs this computer's C library"
    );
    assert!(!is_static_elf(&elf(1, &[LOAD])), "an object file");
    assert!(!is_static_elf(&elf(2, &[])), "no program headers");
    let mut big_endian = elf(2, &[LOAD]);
    big_endian[5] = 2;
    assert!(!is_static_elf(&big_endian));
    let cut = elf(2, &[LOAD, LOAD]);
    assert!(!is_static_elf(&cut[..cut.len() - 60]), "a header past what was read");
    assert!(!is_static_elf(b"\xcf\xfa\xed\xfe macOS"), "a Mach-O build");
    assert!(!is_static_elf(b"#!/bin/sh\n"));
    assert!(!is_static_elf(b""));
}

/// A throwaway folder, removed when dropped.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("nexus-remote-own-host-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(std::fs::create_dir_all(&dir).is_ok());
        Folder(dir)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn beside_finds_only_a_static_host() {
    let empty = Folder::new("empty");
    assert_eq!(beside(&empty.0), None);

    let fit = Folder::new("static");
    assert!(std::fs::write(fit.0.join(FILE), elf(3, &[LOAD])).is_ok());
    assert_eq!(beside(&fit.0), Some(fit.0.join(FILE)));

    let dynamic = Folder::new("dynamic");
    assert!(std::fs::write(dynamic.0.join(FILE), elf(3, &[INTERP, LOAD])).is_ok());
    assert_eq!(beside(&dynamic.0), None);
}

#[test]
fn the_local_host_by_key_beside_and_development() {
    let dev = || Some(PathBuf::from("/dev/build/nexus-host"));
    let here = PathBuf::from("/app/nexus-host");
    let found = || Some(PathBuf::from("/app/nexus-host"));
    let none = || None;
    let unread = || -> Option<PathBuf> { panic!("a build with a key reads no file") };
    // (NEXUS_HOST_BINARY, the updater key, the host beside the app) -> what installs.
    type Case<'a> = (Option<PathBuf>, Option<&'a str>, bool, Option<PathBuf>);
    let cases: [Case; 8] = [
        (None, Some("key"), false, None),
        (None, Some("key"), true, None),
        (None, None, false, None),
        (None, None, true, Some(here.clone())),
        (dev(), Some("key"), false, dev()),
        (dev(), Some("key"), true, dev()),
        (dev(), None, false, dev()),
        (dev(), None, true, dev()),
    ];
    for (development, pubkey, present, want) in cases {
        let got = local_host(development.clone(), pubkey, || if present { found() } else { none() });
        assert_eq!(got, want, "{development:?} {pubkey:?} beside={present}");
    }
    // A shipped build (it has the key) never looks beside itself.
    assert_eq!(local_host(None, Some("key"), unread), None);
}
