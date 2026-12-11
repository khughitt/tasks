//! The task colour recipes tasks publishes in `docs/task-colours.json`
//! (docs/configuration.md#task-colour-recipes): the parameters of the date, priority and
//! title scales, the ID shade, the heading hues and the tree rail scale, and the built-in
//! palette. The binary embeds the published document and
//! reads its parameters from it, so the data other renderers copy is the data this one
//! paints with.

use crate::error::{Error, Result};
use crate::palette::{Palette, Rgb};
use serde::Deserialize;
use std::sync::LazyLock;

/// The recipe version this build reads. A change to fields, input resolution or
/// rendering semantics increments it.
pub const VERSION: u64 = 2;

/// The published document, as embedded.
pub const DOCUMENT: &str = include_str!("../docs/task-colours.json");

static EMBEDDED: LazyLock<Recipe> = LazyLock::new(|| {
    Recipe::parse(DOCUMENT).expect("the embedded task colour recipe parses (recipe tests)")
});

/// The embedded recipe.
pub fn embedded() -> &'static Recipe {
    &EMBEDDED
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Recipe {
    pub version: u64,
    pub default_palette: PaletteSpec,
    pub title: TitleRecipe,
    pub date: DateRecipe,
    pub priority: PriorityRecipe,
    pub id: IdRecipe,
    pub heading: HeadingRecipe,
    pub tree: TreeRecipe,
}

/// A palette as the document spells it: `#rrggbb` strings.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaletteSpec {
    pub fg: String,
    pub bg: String,
    pub cyan: String,
    pub magenta: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TitleRecipe {
    /// OKLab lightness of a title at zero activity, before the contrast repair.
    pub cold_lightness: f64,
    /// How far full activity moves the lightness toward the readable ink.
    pub lightness_span: f64,
    /// Minimum WCAG contrast of a quantized title shade against the background.
    pub min_contrast: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DateRecipe {
    /// Calendar days beyond which every date takes the old end.
    pub horizon_days: f64,
    /// The log curve's offset, in days.
    pub offset_days: f64,
    /// How far the old end sits from the foreground toward the background.
    pub old_toward_background: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriorityRecipe {
    /// How far P0 to P4 sit from magenta toward the scale's end.
    pub steps: [f64; 5],
    /// How far the scale's end sits from the foreground toward the background.
    pub toward_background: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdRecipe {
    /// How far a task ID's shade sits from its project colour toward white, in OKLab.
    pub toward_white: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeadingRecipe {
    /// Below this OKLCH chroma a project colour is too close to grey to carry a hue, and
    /// its headings are bold alone.
    pub min_chroma: f64,
    /// The OKLCH hue turns, in degrees, that headed goals sharing one parent take in
    /// display order, cycling.
    pub goal_turns: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreeRecipe {
    /// How far the first rail sits from its ID shade toward the background.
    pub start_mute: f64,
    /// The depth at which rails reach the readable ink; deeper rails stay there.
    pub depth_cap: usize,
    /// Minimum WCAG contrast of a quantized rail against the background.
    pub min_contrast: f64,
}

#[derive(Deserialize)]
struct Versioned {
    version: u64,
}

impl Recipe {
    /// Parses a recipe document, refusing any version but [`VERSION`] before reading the
    /// rest, so a later document's new fields are never misread.
    pub fn parse(text: &str) -> Result<Recipe> {
        let bad = |detail: String| Error::Config(format!("task colour recipe: {detail}"));
        let versioned: Versioned =
            serde_json::from_str(text).map_err(|error| bad(error.to_string()))?;
        if versioned.version != VERSION {
            return Err(bad(format!(
                "version {} is not supported; this build reads version {VERSION}",
                versioned.version
            )));
        }
        let recipe: Recipe = serde_json::from_str(text).map_err(|error| bad(error.to_string()))?;
        recipe.default_palette.palette().map_err(bad)?;
        if recipe.heading.goal_turns.is_empty() {
            return Err(bad("heading.goal_turns must name at least one turn".into()));
        }
        if recipe.tree.depth_cap < 2 {
            return Err(bad("tree.depth_cap must be at least 2".into()));
        }
        Ok(recipe)
    }

    /// The palette `TASKS_THEME=default` selects.
    pub fn builtin_palette(&self) -> Palette {
        self.default_palette
            .palette()
            .expect("validated when the recipe was parsed")
    }
}

impl PaletteSpec {
    fn palette(&self) -> std::result::Result<Palette, String> {
        let color = |key: &str, hex: &str| {
            Rgb::parse_hex(hex)
                .ok_or_else(|| format!("default_palette.{key}: {hex:?} is not #rrggbb"))
        };
        Ok(Palette {
            fg: color("fg", &self.fg)?,
            bg: color("bg", &self.bg)?,
            cyan: color("cyan", &self.cyan)?,
            magenta: self
                .magenta
                .as_deref()
                .map(|hex| color("magenta", hex))
                .transpose()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_recipe_is_version_two_with_the_shipped_palette() {
        let recipe = embedded();
        assert_eq!(recipe.version, 2);
        let builtin = recipe.builtin_palette();
        assert_eq!(builtin.fg, Rgb::parse_hex("#e5e3d7").unwrap());
        assert_eq!(builtin.bg, Rgb::parse_hex("#13140d").unwrap());
        assert_eq!(builtin.cyan, Rgb::parse_hex("#00d7ff").unwrap());
        assert_eq!(builtin.magenta, Rgb::parse_hex("#d75fd7"));
        assert_eq!(recipe.date.horizon_days, 180.0);
        assert_eq!(recipe.date.offset_days, 0.1);
        assert_eq!(recipe.priority.steps, [0.0, 0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0]);
        assert_eq!(recipe.heading.goal_turns, [120.0, -120.0]);
        assert_eq!(recipe.tree.depth_cap, 6);
    }

    #[test]
    fn an_unknown_version_is_refused_before_its_fields_are_read() {
        let mut value: serde_json::Value = serde_json::from_str(DOCUMENT).unwrap();
        value["version"] = 3.into();
        value["date"] = serde_json::json!({"renamed": true});
        let error = Recipe::parse(&value.to_string()).unwrap_err().to_string();
        assert!(
            error.contains("version 3 is not supported; this build reads version 2"),
            "{error}"
        );
    }

    #[test]
    fn a_missing_parameter_or_bad_colour_is_refused() {
        let mut value: serde_json::Value = serde_json::from_str(DOCUMENT).unwrap();
        value["date"]
            .as_object_mut()
            .unwrap()
            .remove("horizon_days");
        assert!(Recipe::parse(&value.to_string()).is_err());
        let mut value: serde_json::Value = serde_json::from_str(DOCUMENT).unwrap();
        value["default_palette"]["cyan"] = "#00d7f".into();
        let error = Recipe::parse(&value.to_string()).unwrap_err().to_string();
        assert!(error.contains("default_palette.cyan"), "{error}");
        let mut value: serde_json::Value = serde_json::from_str(DOCUMENT).unwrap();
        value["heading"]["goal_turns"] = serde_json::json!([]);
        let error = Recipe::parse(&value.to_string()).unwrap_err().to_string();
        assert!(error.contains("heading.goal_turns"), "{error}");
    }

    /// The published vectors' inputs: named palettes, then each case's palette, project,
    /// today and date (or priority).
    mod vectors {
        use crate::palette::{Palette, Rgb};
        use crate::style::{
            ColorMode, Painter, PriorityScale, Recency, Style, TreeScale, When, goal_hue,
            heading_color,
        };
        use serde_json::{Value, json};

        const TODAY: &str = "2026-11-30";
        const DATES: [&str; 7] = [
            "2026-11-30",
            "2026-11-29",
            "2026-11-23",
            "2026-12-07",
            "2026-06-03",
            "2027-05-29",
            "2025-11-30",
        ];
        const PROJECTS: [Option<&str>; 4] =
            [None, Some("#2a9d8f"), Some("#e76f51"), Some("#8a8a8a")];

        fn document() -> Value {
            serde_json::from_str(super::DOCUMENT).unwrap()
        }

        fn palette(document: &Value, name: &str) -> Palette {
            let spec = &document["palettes"][name];
            let hex = |key: &str| Rgb::parse_hex(spec[key].as_str().unwrap()).unwrap();
            Palette {
                fg: hex("fg"),
                bg: hex("bg"),
                cyan: hex("cyan"),
                magenta: spec["magenta"].as_str().map(|m| Rgb::parse_hex(m).unwrap()),
            }
        }

        fn hex(color: Rgb) -> String {
            format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
        }

        fn day(text: &str) -> time::Date {
            crate::time::calendar_day(text).unwrap()
        }

        /// The SGR parameters a truecolor painter writes for `style`, or "" for none.
        fn decoration(painter: &Painter, style: Style) -> String {
            let painted = painter.paint(style, "x");
            match painted.strip_prefix("\x1b[") {
                Some(rest) => rest.split_once('m').unwrap().0.to_string(),
                None => {
                    assert_eq!(painted, "x");
                    String::new()
                }
            }
        }

        fn painter() -> Painter {
            Painter::new(ColorMode::Always, crate::output::Format::Pretty, true)
        }

        fn date_vectors(document: &Value) -> Vec<Value> {
            let mut rows = Vec::new();
            for name in ["dark", "light", "low-chroma"] {
                let palette = palette(document, name);
                let recency = Recency::new(day(TODAY), &palette);
                let painter = painter().with_recency(recency);
                for project in PROJECTS {
                    let color = project.map(|p| Rgb::parse_hex(p).unwrap());
                    for date in DATES {
                        let rgb = recency.color(When::On(day(date)), color);
                        let style = Style::Date {
                            when: When::On(day(date)),
                            project: color,
                        };
                        rows.push(json!({
                            "palette": name,
                            "project": project,
                            "today": TODAY,
                            "date": date,
                            "distance": (day(TODAY) - day(date)).whole_days().unsigned_abs(),
                            "rgb": hex(rgb),
                            "sgr": decoration(&painter, style),
                        }));
                    }
                }
            }
            rows
        }

        fn priority_vectors(document: &Value) -> Vec<Value> {
            let mut rows = Vec::new();
            for name in ["dark", "light", "low-chroma", "dark-without-magenta"] {
                let palette = palette(document, name);
                let painter = match palette.magenta {
                    Some(magenta) => {
                        painter().with_priority_scale(PriorityScale::new(magenta, &palette))
                    }
                    None => painter(),
                };
                for priority in 0..=4u8 {
                    let sgr = decoration(&painter, Style::Priority(priority));
                    let rgb = palette
                        .magenta
                        .map(|magenta| hex(PriorityScale::new(magenta, &palette).color(priority)));
                    rows.push(json!({
                        "palette": name,
                        "priority": priority,
                        "rgb": rgb,
                        "bold": sgr.split(';').next() == Some("1"),
                        "sgr": sgr,
                    }));
                }
            }
            rows
        }

        /// Each project's lane heading, then its first four headed sibling goals.
        fn heading_vectors() -> Vec<Value> {
            let mut rows = Vec::new();
            for project in PROJECTS {
                let color = project.map(|p| Rgb::parse_hex(p).unwrap());
                rows.push(json!({
                    "project": project,
                    "role": "lane",
                    "ordinal": null,
                    "rgb": heading_color(color).map(hex),
                }));
                for ordinal in 0..4 {
                    rows.push(json!({
                        "project": project,
                        "role": "goal",
                        "ordinal": ordinal,
                        "rgb": color.and_then(|c| goal_hue(c, ordinal)).map(hex),
                    }));
                }
            }
            rows
        }

        /// The rail at each depth, one past the cap, for each palette and project.
        fn tree_vectors(document: &Value) -> Vec<Value> {
            let mut rows = Vec::new();
            for name in ["dark", "light", "low-chroma"] {
                let scale = TreeScale::new(&palette(document, name));
                for project in PROJECTS {
                    let color = project.map(|p| Rgb::parse_hex(p).unwrap());
                    for depth in 1..=7 {
                        rows.push(json!({
                            "palette": name,
                            "project": project,
                            "depth": depth,
                            "rgb": hex(scale.color(color, depth)),
                        }));
                    }
                }
            }
            rows
        }

        /// The published vectors are what this renderer paints. On a mismatch the message
        /// carries the computed rows, for a deliberate update with a version decision.
        #[test]
        fn the_published_vectors_reproduce() {
            let document = document();
            for (key, actual) in [
                ("date_vectors", date_vectors(&document)),
                ("priority_vectors", priority_vectors(&document)),
                ("heading_vectors", heading_vectors()),
                ("tree_vectors", tree_vectors(&document)),
            ] {
                let published = document[key].as_array().unwrap();
                assert!(
                    published == &actual,
                    "{key} differ from the renderer:\n{}",
                    serde_json::to_string(&actual).unwrap()
                );
            }
        }

        #[test]
        fn the_vectors_cover_both_directions_the_horizon_and_beyond() {
            let rows = date_vectors(&document());
            let distances: std::collections::BTreeSet<u64> = rows
                .iter()
                .map(|row| row["distance"].as_u64().unwrap())
                .collect();
            assert_eq!(distances, [0, 1, 7, 180, 365].into_iter().collect());
            let at = |date: &str| {
                rows.iter()
                    .find(|row| {
                        row["date"] == date && row["palette"] == "dark" && row["project"].is_null()
                    })
                    .unwrap()["rgb"]
                    .clone()
            };
            assert_eq!(at("2026-11-23"), at("2026-12-07"), "seven days either side");
            assert_eq!(
                at("2026-11-30"),
                "#00d7ff",
                "today is cyan without a project"
            );
        }
    }
}
