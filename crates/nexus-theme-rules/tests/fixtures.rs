//! Runs every case in `fixtures/*.json`: the cases any implementation of these rules must agree on.

use std::fs;
use std::path::Path;

use nexus_theme_rules::{Refusal, Theme, account, account_theme, layout, theme, tokens};
use serde_json::{Map, Value};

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

/// A theme's fields a case may check: its modes, whether it has a layout, each mode as stored, the layout as stored.
fn theme_fields(theme: &Theme, out: &mut Map<String, Value>) {
    out.insert("modes".into(), modes(theme).into());
    out.insert("layout".into(), theme.layout.is_some().into());
    out.insert(
        "light".into(),
        theme.light.as_ref().map_or(Value::Null, theme::mode_json),
    );
    out.insert("dark".into(), theme.dark.as_ref().map_or(Value::Null, theme::mode_json));
    out.insert(
        "layoutJson".into(),
        theme.layout.as_ref().map_or(Value::Null, layout::to_json),
    );
}

/// What a case's input gives, in the fixture's terms, or every refusal.
fn outcome(suite: &str, input: &Value) -> Result<Value, Vec<Refusal>> {
    let mut out = Map::new();
    match suite {
        "account_theme" => {
            let checked = account_theme::check(input)?;
            theme_fields(&checked.theme, &mut out);
            out.insert("name".into(), checked.name.into());
        }
        "catalog_manifest" => {
            let theme = theme::parse(input, &tokens::CATALOG).map_err(|refusal| vec![refusal])?;
            theme_fields(&theme, &mut out);
        }
        "layout" => {
            let layout = layout::parse(input).map_err(|refusal| vec![refusal])?;
            out.insert(
                "focus".into(),
                layout
                    .focus
                    .as_ref()
                    .map_or(Value::Null, |focus| focus.tool.clone().into()),
            );
            out.insert("tools".into(), layout.tools.clone().map_or(Value::Null, Value::from));
            out.insert("json".into(), layout::to_json(&layout));
        }
        "catalog_stored" => {
            let stored = theme::stored_json(input, &tokens::CATALOG).map_err(|refusal| vec![refusal])?;
            out.insert("stored".into(), stored);
        }
        "account_write" => {
            let record = account::check_write(input)?;
            out.insert("imported".into(), record.imported.len().into());
        }
        "account" => {
            let record = account::check(input)?;
            out.insert("imported".into(), record.imported.len().into());
            match record.resolve().map_err(|refusal| vec![refusal])? {
                None => {
                    out.insert("worn".into(), Value::Null);
                }
                Some(worn) => {
                    out.insert("worn".into(), worn.id.into());
                    out.insert("modes".into(), modes(&worn.theme).into());
                }
            }
        }
        other => panic!("unknown suite {other}"),
    }
    Ok(Value::Object(out))
}

/// Every `*.json` in `dir`, sorted.
fn json_files(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .expect("fixtures")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    files.sort();
    files
}

#[test]
fn every_fixture_case_holds() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let mut cases = 0;
    // `server/`: the server's write and storage forms. Rust runs them; other runners follow as they gain those kinds.
    let files: Vec<_> = json_files(&dir)
        .into_iter()
        .chain(json_files(&dir.join("server")))
        .collect();
    for path in &files {
        let file: Value = serde_json::from_str(&fs::read_to_string(path).expect("readable")).expect("JSON");
        let suite = file["suite"].as_str().expect("a suite");
        for case in file["cases"].as_array().expect("cases") {
            cases += 1;
            let name = case["name"].as_str().expect("a name");
            let expect = &case["expect"];
            let got = outcome(suite, &case["input"]);
            if expect["ok"] == true {
                let got = got.unwrap_or_else(|refusals| panic!("{suite}: {name}: refused ({refusals:?})"));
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
                let refusals = match got {
                    Ok(value) => panic!("{suite}: {name}: accepted ({value}), expected {code}"),
                    Err(refusals) => refusals,
                };
                assert_eq!(refusals[0].code, code, "{suite}: {name}: {refusals:?}");
                // `at`: where the first refusal applies, as the server names it (a contrast ratio included).
                if let Some(at) = expect.get("at").and_then(Value::as_str) {
                    assert_eq!(refusals[0].at, at, "{suite}: {name}: at");
                }
                // `codes`: every refusal, in any order.
                if let Some(codes) = expect.get("codes").and_then(Value::as_array) {
                    let mut want: Vec<&str> = codes.iter().filter_map(Value::as_str).collect();
                    let mut got: Vec<&str> = refusals.iter().map(|refusal| refusal.code).collect();
                    want.sort_unstable();
                    got.sort_unstable();
                    assert_eq!(got, want, "{suite}: {name}: every refusal");
                }
            }
        }
    }
    assert!(cases >= 60, "only {cases} cases ran");
}

#[test]
fn the_built_ins_check_out_and_carry_one_mode() {
    for id in nexus_theme_rules::builtin::IDS {
        let theme = nexus_theme_rules::builtin::find(id).unwrap_or_else(|| panic!("{id}"));
        assert_eq!(modes(&theme).len(), 1, "{id}");
    }
}
