//! What a check answers, as JSON, in the shared fixtures' terms (crates/nexus-theme-rules/tests/fixtures.rs).

use nexus_theme_rules::{Refusal, Theme, account, account_theme, layout, theme, tokens};
use serde_json::{Map, Value, json};

/// `input` checked as `kind` (see the crate's docs): `{ "ok": true, … }`, or `{ "ok": false, "code", "at", "codes",
/// "refusals" }` with the first refusal's `code` and `at`, then every refusal.
pub fn check_value(kind: &str, input: &Value) -> Value {
    let one = |refusal: Refusal| vec![refusal];
    let answer: Result<Map<String, Value>, Vec<Refusal>> = match kind {
        "account_theme" => account_theme::check(input).map(|checked| {
            let mut out = theme_fields(&checked.theme);
            out.insert("name".into(), checked.name.clone().into());
            out.insert("json".into(), account_theme::to_json(&checked));
            out
        }),
        "catalog_manifest" => theme::parse(input, &tokens::CATALOG)
            .map(|theme| theme_fields(&theme))
            .map_err(one),
        "layout" => layout::parse(input).map(|layout| layout_fields(&layout)).map_err(one),
        "account" => account::check(input).and_then(|record| {
            let mut out = Map::new();
            out.insert("imported".into(), record.imported.len().into());
            match record.resolve().map_err(one)? {
                None => {
                    out.insert("worn".into(), Value::Null);
                }
                Some(worn) => {
                    out.extend(theme_fields(&worn.theme));
                    out.insert("worn".into(), worn.id.into());
                }
            }
            Ok(out)
        }),
        _ => {
            return refused(&[Refusal {
                code: "unknown_kind",
                at: kind.to_string(),
            }]);
        }
    };
    match answer {
        Ok(mut fields) => {
            fields.insert("ok".into(), true.into());
            Value::Object(fields)
        }
        Err(refusals) => refused(&refusals),
    }
}

/// A refusal answer: the first refusal's code and place, then every refusal.
pub(crate) fn refused(refusals: &[Refusal]) -> Value {
    let first = refusals.first();
    json!({
        "ok": false,
        "code": first.map_or("", |refusal| refusal.code),
        "at": first.map_or("", |refusal| refusal.at.as_str()),
        "codes": refusals.iter().map(|refusal| refusal.code).collect::<Vec<_>>(),
        "refusals": refusals
            .iter()
            .map(|refusal| json!({ "code": refusal.code, "at": refusal.at }))
            .collect::<Vec<_>>(),
    })
}

/// A theme's fields: its modes, whether it has a layout, each mode as the server stores it, the layout as stored.
fn theme_fields(theme: &Theme) -> Map<String, Value> {
    let mut out = Map::new();
    let modes: Vec<&str> = [("light", theme.light.is_some()), ("dark", theme.dark.is_some())]
        .into_iter()
        .filter(|(_, has)| *has)
        .map(|(mode, _)| mode)
        .collect();
    out.insert("modes".into(), modes.into());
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
    out
}

fn layout_fields(layout: &layout::Layout) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert(
        "focus".into(),
        layout
            .focus
            .as_ref()
            .map_or(Value::Null, |focus| focus.tool.clone().into()),
    );
    out.insert("tools".into(), layout.tools.clone().map_or(Value::Null, Value::from));
    out.insert("json".into(), layout::to_json(layout));
    out
}
