//! Runs every case in `fixtures/*.json`: the cases any implementation of these rules must agree on.

use std::fs;
use std::path::Path;

use nexus_theme_rules::{Refusal, Theme, account, layout, theme, tokens};
use serde_json::Value;

fn modes(theme: &Theme) -> Vec<&'static str> {
    let mut modes = Vec::new();
    if theme.light.is_some() {
        modes.push("light");
    }
    if theme.dark.is_some() {
        modes.push("dark");
    }
    modes
}

/// What a case's input gives, in the fixture's terms.
fn outcome(suite: &str, input: &Value) -> Result<Value, Refusal> {
    let mut out = serde_json::Map::new();
    match suite {
        "account_theme" | "catalog_manifest" => {
            let set = if suite == "account_theme" {
                &tokens::ACCOUNT
            } else {
                &tokens::CATALOG
            };
            let theme = theme::parse(input, set)?;
            out.insert("modes".into(), modes(&theme).into());
            out.insert("layout".into(), theme.layout.is_some().into());
        }
        "layout" => {
            let layout = layout::parse(input)?;
            out.insert(
                "focus".into(),
                layout.focus.map_or(Value::Null, |focus| focus.tool.into()),
            );
            out.insert("tools".into(), layout.tools.map_or(Value::Null, Value::from));
        }
        "account" => match account::read(input)?.resolve()? {
            None => {
                out.insert("worn".into(), Value::Null);
            }
            Some(worn) => {
                out.insert("worn".into(), worn.id.into());
                out.insert("modes".into(), modes(&worn.theme).into());
            }
        },
        other => panic!("unknown suite {other}"),
    }
    Ok(Value::Object(out))
}

#[test]
fn every_fixture_case_holds() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let mut cases = 0;
    let mut files: Vec<_> = fs::read_dir(&dir)
        .expect("fixtures")
        .flatten()
        .map(|entry| entry.path())
        .collect();
    files.sort();
    for path in files
        .iter()
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
    {
        let file: Value = serde_json::from_str(&fs::read_to_string(path).expect("readable")).expect("JSON");
        let suite = file["suite"].as_str().expect("a suite");
        for case in file["cases"].as_array().expect("cases") {
            cases += 1;
            let name = case["name"].as_str().expect("a name");
            let expect = &case["expect"];
            let got = outcome(suite, &case["input"]);
            if expect["ok"] == true {
                let got = got.unwrap_or_else(|refusal| panic!("{suite}: {name}: refused ({refusal})"));
                // Each field the case names must match; fields it leaves out are not checked.
                for (field, want) in expect
                    .as_object()
                    .expect("an object")
                    .iter()
                    .filter(|(field, _)| *field != "ok")
                {
                    assert_eq!(&got[field], want, "{suite}: {name}: {field}");
                }
            } else {
                let code = expect["code"].as_str().expect("a code");
                match got {
                    Ok(value) => panic!("{suite}: {name}: accepted ({value}), expected {code}"),
                    Err(refusal) => assert_eq!(refusal.code, code, "{suite}: {name}: {refusal}"),
                }
            }
        }
    }
    assert!(cases >= 40, "only {cases} cases ran");
}

#[test]
fn the_built_ins_check_out_and_carry_one_mode() {
    for id in nexus_theme_rules::builtin::IDS {
        let theme = nexus_theme_rules::builtin::find(id).unwrap_or_else(|| panic!("{id}"));
        assert_eq!(modes(&theme).len(), 1, "{id}");
    }
}
