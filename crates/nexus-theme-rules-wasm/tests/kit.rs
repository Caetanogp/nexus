//! The JSON answers keep to the shared fixtures, and the WebAssembly build in the kit (`packages/kit/src/theme-rules/`)
//! was made from these sources: a rule that changes without a rebuild fails here, where CI runs every Rust change.

use std::fs;
use std::path::{Path, PathBuf};

use nexus_theme_rules_wasm::check_value;
use serde_json::Value;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn every_fixture_case_answers_as_the_fixtures_say() {
    let dir = repo().join("crates/nexus-theme-rules/fixtures");
    let mut files: Vec<_> = fs::read_dir(&dir)
        .expect("fixtures")
        .flatten()
        .map(|entry| entry.path())
        .collect();
    files.sort();
    let mut cases = 0;
    for path in files
        .iter()
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
    {
        let file: Value = serde_json::from_str(&fs::read_to_string(path).expect("readable")).expect("JSON");
        let suite = file["suite"].as_str().expect("a suite");
        for case in file["cases"].as_array().expect("cases") {
            cases += 1;
            let name = case["name"].as_str().expect("a name");
            let got = check_value(suite, &case["input"]);
            let expect = case["expect"].as_object().expect("an object");
            if expect["ok"] == true {
                assert_eq!(got["ok"], true, "{suite}: {name}: {got}");
                for (field, want) in expect.iter().filter(|(field, _)| *field != "ok") {
                    assert_eq!(&got[field], want, "{suite}: {name}: {field}");
                }
            } else {
                assert_eq!(got["ok"], false, "{suite}: {name}: accepted ({got})");
                assert_eq!(got["code"], expect["code"], "{suite}: {name}: {got}");
                // `codes`: every refusal, in any order.
                if let Some(codes) = expect.get("codes").and_then(Value::as_array) {
                    let sorted = |list: &[Value]| {
                        let mut out: Vec<String> = list.iter().filter_map(Value::as_str).map(str::to_string).collect();
                        out.sort_unstable();
                        out
                    };
                    let got_codes = got["codes"].as_array().map(Vec::as_slice).unwrap_or_default();
                    assert_eq!(sorted(got_codes), sorted(codes), "{suite}: {name}: every refusal");
                }
            }
        }
    }
    assert!(cases >= 60, "only {cases} cases ran");
}

/// The files the build reads, as `packages/kit/scripts/build-theme-rules.mjs` lists them: path from the repository
/// root with `/`, sorted.
fn sources() -> Vec<String> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
        for entry in fs::read_dir(dir).expect("readable").flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, root, out);
            } else {
                let relative = path.strip_prefix(root).expect("inside the repository");
                out.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let root = repo().canonicalize().expect("the repository");
    let mut out = Vec::new();
    for dir in [
        "crates/nexus-theme-rules/src",
        "crates/nexus-theme-rules/fixtures",
        "crates/nexus-theme-rules-wasm/src",
    ] {
        walk(&root.join(dir), &root, &mut out);
    }
    out.extend([
        "crates/nexus-theme-rules/Cargo.toml".to_string(),
        "crates/nexus-theme-rules-wasm/Cargo.toml".to_string(),
    ]);
    out.sort();
    out
}

/// FNV-1a (64 bits) over each source's path, a newline, its text without carriage returns, and a newline: the same
/// on every checkout, whatever its line endings.
fn source_hash() -> String {
    let root = repo();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for path in sources() {
        let text = fs::read_to_string(root.join(&path))
            .expect("readable")
            .replace('\r', "");
        let entry = format!("{path}\n{text}\n");
        for byte in entry.bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    format!("{hash:016x}")
}

#[test]
fn the_kit_carries_a_build_of_these_rules() {
    let stamp = repo().join("packages/kit/src/theme-rules/source-hash.txt");
    let built = fs::read_to_string(&stamp).unwrap_or_default();
    assert_eq!(
        built.trim(),
        source_hash(),
        "the theme rules changed since the kit's WebAssembly build: run `node packages/kit/scripts/build-theme-rules.mjs`"
    );
}
