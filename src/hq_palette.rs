//! Colours for the harness and model identifiers already shown in pretty task views.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::Deserialize;

use crate::palette::Rgb;

#[derive(Deserialize)]
struct Harness {
    rgb: String,
    aliases: Vec<String>,
}

#[derive(Deserialize)]
struct Vendor {
    rgb: String,
    prefix: String,
}

#[derive(Deserialize)]
struct Model {
    rgb: String,
    family: String,
}

#[derive(Deserialize)]
struct Palette {
    version: u8,
    harness: HashMap<String, Harness>,
    vendor: HashMap<String, Vendor>,
    model: HashMap<String, Model>,
    #[cfg(test)]
    case: Vec<Case>,
}

static PALETTE: LazyLock<Palette> = LazyLock::new(|| {
    let palette: Palette = toml::from_str(include_str!("../tools/palette.toml"))
        .expect("embedded HQ palette is valid TOML");
    assert_eq!(palette.version, 1, "unsupported HQ palette version");
    palette
});

pub(crate) fn harness(name: &str) -> Option<Rgb> {
    let entry = PALETTE.harness.get(name).or_else(|| {
        PALETTE
            .harness
            .values()
            .find(|entry| entry.aliases.iter().any(|alias| alias == name))
    })?;
    Some(Rgb::parse_hex(&entry.rgb).expect("HQ harness colour is #rrggbb"))
}

fn model_identity(raw: &str) -> (&str, &str) {
    let lower = raw.to_lowercase();
    let mut tokens = lower.split('-');
    let prefix = tokens.next().unwrap_or_default();
    if let Some((key, _)) = PALETTE
        .vendor
        .iter()
        .find(|(_, entry)| entry.prefix == prefix)
    {
        for token in tokens {
            if let Some((matched, _)) = PALETTE.model.get_key_value(&format!("{prefix}-{token}")) {
                return (matched, "family");
            }
        }
        return (key, "vendor");
    }
    if let Some((key, _)) = PALETTE
        .model
        .iter()
        .find(|(_, entry)| entry.family == prefix)
    {
        return (key, "family");
    }
    ("", "none")
}

pub(crate) fn model(raw: &str) -> Option<Rgb> {
    let (key, kind) = model_identity(raw);
    let hex = match kind {
        "family" => &PALETTE.model[key].rgb,
        "vendor" => &PALETTE.vendor[key].rgb,
        _ => return None,
    };
    Some(Rgb::parse_hex(hex).expect("HQ model colour is #rrggbb"))
}

#[cfg(test)]
#[derive(Deserialize)]
struct Case {
    raw: String,
    expect: String,
    #[serde(rename = "match")]
    kind: String,
}

#[cfg(test)]
#[test]
fn hq_model_classifier_vectors() {
    for case in &PALETTE.case {
        assert_eq!(
            model_identity(&case.raw),
            (case.expect.as_str(), case.kind.as_str()),
            "{}",
            case.raw
        );
    }
}
