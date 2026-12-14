//! The bundled vocabulary and the local entries that refine it.

use crate::error::{Error, Result};
use crate::format::validate_line;
use crate::palette::Rgb;
use std::collections::BTreeMap;

const SHARED_SOURCE: &str = "bundled tags/shared.toml";
const SHARED: &str = include_str!("shared.toml");

pub(crate) type Colors = BTreeMap<String, Rgb>;

pub(crate) type Entries = BTreeMap<String, toml::Value>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Origin {
    Shared,
    Project,
}

#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct Definition {
    pub(crate) meaning: String,
    pub(crate) origin: Origin,
    pub(crate) color: Option<Rgb>,
}

#[derive(Clone, Debug)]
pub(crate) struct Dictionary {
    pub(crate) checked: bool,
    definitions: BTreeMap<String, Definition>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DetailedEntry {
    meaning: String,
    color: Option<String>,
}

impl Dictionary {
    pub(crate) fn load(local: Option<Entries>, local_source: &str) -> Result<Self> {
        Self::resolve(SHARED, local, local_source)
    }

    fn resolve(shared: &str, local: Option<Entries>, local_source: &str) -> Result<Self> {
        let entries = toml::from_str(shared)
            .map_err(|error| Error::Config(format!("{SHARED_SOURCE}: {error}")))?;
        let mut definitions = parse_entries(entries, SHARED_SOURCE, Origin::Shared)?;
        let checked = local.is_some();
        if let Some(local) = local {
            for (tag, mut definition) in parse_entries(local, local_source, Origin::Project)? {
                if definition.color.is_none()
                    && let Some(shared) = definitions.get(&tag)
                    && shared.meaning == definition.meaning
                {
                    definition.color = shared.color;
                }
                definitions.insert(tag, definition);
            }
        }
        Ok(Self {
            checked,
            definitions,
        })
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &Definition)> {
        self.definitions
            .iter()
            .map(|(tag, definition)| (tag.as_str(), definition))
    }

    pub(crate) fn get(&self, tag: &str) -> Option<&Definition> {
        self.definitions.get(tag)
    }
}

fn parse_entries(
    entries: Entries,
    source: &str,
    origin: Origin,
) -> Result<BTreeMap<String, Definition>> {
    entries
        .into_iter()
        .map(|(tag, entry)| {
            let config_error = |detail: &dyn std::fmt::Display| {
                Error::Config(format!("{source}: [tags] {tag:?}: {detail}"))
            };
            validate_line("tag", &tag).map_err(|error| config_error(&error))?;
            let DetailedEntry { meaning, color } = match entry {
                toml::Value::String(meaning) => DetailedEntry {
                    meaning,
                    color: None,
                },
                table @ toml::Value::Table(_) => {
                    table.try_into().map_err(|error| config_error(&error))?
                }
                _ => return Err(config_error(&"expected a meaning string or a table")),
            };
            validate_line("meaning", &meaning).map_err(|error| config_error(&error))?;
            let color = color
                .map(|hex| {
                    Rgb::parse_hex(&hex)
                        .ok_or_else(|| config_error(&format_args!("color {hex:?} must be #RRGGBB")))
                })
                .transpose()?;
            Ok((
                tag,
                Definition {
                    meaning,
                    origin,
                    color,
                },
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_dictionary_bundles_the_approved_names_and_meanings() {
        let dictionary = Dictionary::load(None, "project config").unwrap();
        assert!(!dictionary.checked);
        let meanings: Vec<_> = dictionary
            .definitions
            .iter()
            .map(|(tag, definition)| {
                assert_eq!(definition.origin, Origin::Shared);
                (tag.as_str(), definition.meaning.as_str())
            })
            .collect();
        assert_eq!(
            meanings,
            [
                (
                    "cross-project",
                    "Work spanning more than one registered project."
                ),
                (
                    "decayed",
                    "Left the open set after its lifetime passed with no attention; tasks revive restores it."
                ),
                (
                    "docs",
                    "Guides, reference documentation, and documentation maintenance."
                ),
                ("feedback", "A report about a tool, filed with its owner."),
                (
                    "friction",
                    "Feedback category: using the tool was harder than expected."
                ),
                (
                    "gap",
                    "Feedback category: the tool lacks a capability needed for the work."
                ),
                (
                    "idea",
                    "Feedback category: a proposed improvement to the tool."
                ),
                ("keep", "Exempt from decay."),
                (
                    "merge-hold",
                    "A blocked task that holds local main fixed for a quiet run's exact pin; closing it releases the hold."
                ),
                ("needs-curation", "Queue this task for sampled curation."),
                (
                    "positive",
                    "Feedback category: a specific way the tool helped."
                ),
                ("question", "An open question to investigate or answer."),
                ("quick-add", "Captured or routed through quick add."),
            ]
        );
    }

    #[test]
    fn tag_dictionary_inherits_color_only_for_the_same_meaning() {
        let shared = "docs = { meaning = 'Reference.', color = '#123456' }";
        for (local, expected_origin, expected_color) in [
            ("docs = 'Reference.'", Origin::Project, Some("#123456")),
            ("docs = 'Reference!'", Origin::Project, None),
            (
                "docs = { meaning = 'Local.', color = '#abcdef' }",
                Origin::Project,
                Some("#abcdef"),
            ),
            ("local = 'Local.'", Origin::Shared, Some("#123456")),
        ] {
            let dictionary = Dictionary::resolve(
                shared,
                Some(toml::from_str(local).unwrap()),
                "project config",
            )
            .unwrap();
            assert!(dictionary.checked);
            let docs = dictionary.get("docs").unwrap();
            assert_eq!(docs.origin, expected_origin, "{local}");
            assert_eq!(
                docs.color,
                expected_color.and_then(Rgb::parse_hex),
                "{local}"
            );
            if expected_origin == Origin::Shared {
                let local = dictionary.get("local").unwrap();
                assert_eq!(local.meaning, "Local.");
                assert_eq!(local.origin, Origin::Project);
                assert_eq!(local.color, None);
            }
        }
    }

    #[test]
    fn tag_dictionary_rejects_invalid_bundled_entries_at_the_source() {
        for (bad, field) in [
            ("example = { meaning = 'Local.', color = '#111' }", "color"),
            ("example = { color = '#112233' }", "meaning"),
            ("example = { meaning = 'Local.', extra = 1 }", "extra"),
            ("example = { meaning = true }", "meaning"),
            ("example = []", "string"),
            ("example = ''", "meaning"),
            (r#"example = "first\nsecond""#, "meaning"),
            (r#""" = 'Meaning.'"#, "tag"),
            (r#""first\nsecond" = 'Meaning.'"#, "single line"),
            ("example = 'a'\nexample = 'b'", "duplicate"),
        ] {
            let text = format!("valid = 'Meaning.'\n{bad}");
            let error = Dictionary::resolve(&text, None, "project config")
                .unwrap_err()
                .to_string();
            assert!(
                error.contains(SHARED_SOURCE) && error.contains(field),
                "{bad}: {error}"
            );
            if !bad.starts_with('"') {
                assert!(error.contains("example"), "{bad}: {error}");
            }
        }
    }
}
