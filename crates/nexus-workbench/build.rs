use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde_json::Value;

fn generate(manifest: &Path) {
    let path = manifest.join("contract/cloud-start-refusals.json");
    println!("cargo::rerun-if-changed={}", path.display());
    let input = std::fs::read_to_string(path).expect("read the Gateway contract");
    let contract: Value = serde_json::from_str(&input).expect("parse the Gateway contract");
    let mut codes = BTreeSet::new();
    for (path, operation) in [
        ("/v1/sessions", "createSession"),
        ("/v1/cloud/machines", "createCloudMachine"),
    ] {
        let post = &contract["paths"][path]["post"];
        assert_eq!(post["operationId"], operation);
        let statuses = post["x-nexus-refusal-codes"].as_object().expect("start refusal codes");
        let listed: Vec<_> = statuses
            .values()
            .flat_map(|codes| codes.as_array().expect("refusal codes by status"))
            .map(|code| code.as_str().expect("refusal code"))
            .collect();
        assert!(!listed.is_empty(), "{operation} must list its refusal codes");
        codes.extend(listed);
    }

    let mut variants = String::new();
    let mut parse = String::new();
    for code in codes {
        let variant: String = code
            .split('_')
            .map(|word| {
                assert!(
                    !word.is_empty() && word.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()),
                    "invalid refusal code: {code}"
                );
                format!("{}{}", word[..1].to_ascii_uppercase(), &word[1..])
            })
            .collect();
        writeln!(variants, "    {variant},").expect("write enum variant");
        writeln!(parse, "            {code:?} => Some(Self::{variant}),").expect("write parse arm");
    }

    let source = format!(
        "enum CloudStartRefusal {{\n{variants}}}\n\n\
         impl CloudStartRefusal {{\n    fn from_code(code: &str) -> Option<Self> {{\n        match code {{\n{parse}\
                     _ => None,\n        }}\n    }}\n}}\n",
    );
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    std::fs::write(out.join("cloud_start_refusals.rs"), source).expect("write the generated refusal enum");
}

fn main() {
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"));
    generate(&manifest);
}
