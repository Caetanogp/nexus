// Included by `apps/desktop/build.rs`, `crates/nexus-desktop-ui/build.rs` and `crates/nexus-desktop-agents/build.rs`.
// It uses `Path` and `PathBuf` from `version.rs`, or from the including script.

/// The files that `sources` embed with `held!("marks/x.svg")`, copied to `$OUT_DIR/held/`, where the macro reads
/// them. `sources` and `assets` (the desktop app's `assets/` folder) are relative to the crate's manifest. The app
/// scans the `ui` crate's `assets.rs` too, so its own tests see the same `cfg(nexus_marks_held)`. A file missing from `assets/` stops the build, unless the build opts in with NEXUS_HELD_STAND_INS=1.
/// This repository does (its .cargo/config.toml): it leaves out the logos pending clearance, so each gets
/// `assets/held/stand-in.svg` (or `.png`), a plain ring, or its own neutral stand-in there (`app-mark.svg`). Any
/// stand-in sets `cfg(nexus_marks_held)`, so the tests that check a real mark's drawing skip. A stand-in for the
/// wordmark also sets `cfg(nexus_wordmark_held)`: the sidebar then leaves out "by NEXUS", since a ring after "by" reads
/// as a broken image.
fn held_assets(sources: &[&str], assets: &str) {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets OUT_DIR")).join("held");
    println!("cargo::rustc-check-cfg=cfg(nexus_marks_held)");
    println!("cargo::rustc-check-cfg=cfg(nexus_wordmark_held)");
    let mut names = std::collections::BTreeSet::new();
    for source in sources {
        println!("cargo::rerun-if-changed={source}");
        let text = std::fs::read_to_string(manifest.join(source)).unwrap_or_else(|e| panic!("read {source}: {e}"));
        for piece in text.split("held!(\"").skip(1) {
            if let Some((name, _)) = piece.split_once('"') {
                names.insert(name.to_string());
            }
        }
    }
    let mut stand_ins = 0;
    let mut wordmark_held = false;
    for name in &names {
        let real = manifest.join(assets).join(name);
        let bytes = match std::fs::read(&real) {
            Ok(bytes) => {
                println!("cargo::rerun-if-changed={}", real.display());
                bytes
            }
            Err(_) => {
                stand_ins += 1;
                wordmark_held |= name == "brand/nexus-wordmark.svg";
                // Its own stand-in when assets/held/ has one by the same file name (`app-mark.svg`: the layered mark
                // the animations cut up), else the generic ring.
                let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("svg");
                let own = Path::new(name)
                    .file_name()
                    .map(|file| manifest.join(assets).join("held").join(file));
                let stand_in = own
                    .filter(|path| path.is_file())
                    .unwrap_or_else(|| manifest.join(assets).join(format!("held/stand-in.{ext}")));
                std::fs::read(&stand_in).unwrap_or_else(|e| panic!("no stand-in for {name}: {e}"))
            }
        };
        let target = out.join(name);
        if std::fs::read(&target).ok().as_deref() != Some(bytes.as_slice()) {
            std::fs::create_dir_all(target.parent().expect("a file has a folder")).expect("create $OUT_DIR/held");
            std::fs::write(&target, bytes).expect("write a held asset");
        }
    }
    // A stand-in only where the build opts in: the open-source repo's .cargo/config.toml sets NEXUS_HELD_STAND_INS=1.
    // Anywhere else a missing logo is a mistyped `held!` path or a deleted mark, so the build stops.
    println!("cargo::rerun-if-env-changed=NEXUS_HELD_STAND_INS");
    if stand_ins > 0 && std::env::var("NEXUS_HELD_STAND_INS").as_deref() != Ok("1") {
        let missing: Vec<_> = names
            .iter()
            .filter(|n| !manifest.join(assets).join(n).is_file())
            .collect();
        panic!("these logos are not in assets/ (set NEXUS_HELD_STAND_INS=1 to build stand-ins): {missing:?}");
    }
    if stand_ins > 0 {
        // A folder that comes back (a new mark) reruns this, so the real file replaces its stand-in.
        println!("cargo::rerun-if-changed={assets}");
        println!("cargo::rustc-cfg=nexus_marks_held");
        if wordmark_held {
            println!("cargo::rustc-cfg=nexus_wordmark_held");
        }
        println!(
            "cargo::warning={stand_ins} of {} logos are not in the tree: they build as a generic stand-in",
            names.len()
        );
    }
}
