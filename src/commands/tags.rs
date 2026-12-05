use super::ReadCtx;
use crate::error::{Error, Result};
use crate::model::Status;
use crate::output::{Output, TagDefinitionRow, TagDefinitionsOut, TagRow, TagsOut};
use crate::palette::Rgb;
use crate::registry::Registry;
use crate::repo::Project;
use crate::scope::Scope;
use crate::tags::{Colors, Dictionary};
use std::collections::{BTreeMap, BTreeSet};

/// Tag frequencies over the selection, with meanings from the projects that use each tag.
pub fn run(mut ctx: ReadCtx, statuses: Vec<String>, paint: bool) -> Result<Output> {
    let statuses = statuses
        .iter()
        .map(|status| Status::parse(status))
        .collect::<Result<Vec<_>>>()?;
    let all = ctx.scan_mixed()?;
    let mut rows: BTreeMap<&str, TagRow> = BTreeMap::new();
    for task in all.iter().filter(|task| {
        if statuses.is_empty() {
            task.status.is_open()
        } else {
            statuses.contains(&task.status)
        }
    }) {
        // A task counts once per tag, however many times the tag is listed on it.
        let distinct: BTreeSet<&str> = task.tags.iter().map(String::as_str).collect();
        for tag in distinct {
            let row = rows.entry(tag).or_insert_with(|| TagRow {
                tag: tag.to_string(),
                meaning: None,
                color: None,
                count: 0,
                projects: BTreeMap::new(),
            });
            row.count += 1;
            *row.projects.entry(task.id.prefix.clone()).or_default() += 1;
        }
    }
    let dictionaries: BTreeMap<_, _> = ctx
        .scope
        .projects()
        .iter()
        .map(|project| (project.prefix.as_str(), &project.tags))
        .collect();
    let mut colors = paint.then(|| ColorLookup::new(&ctx.registry));
    for row in rows.values_mut() {
        if let Some(warning) = resolve_row(row, &dictionaries, colors.as_mut()) {
            ctx.warnings.push(warning);
        }
    }
    if let Some(lookup) = colors {
        ctx.warnings.extend(lookup.into_warnings());
    }
    let mut tags: Vec<TagRow> = rows.into_values().collect();
    tags.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.tag.cmp(&b.tag)));
    Ok(Output::Tags(TagsOut {
        tags,
        warnings: ctx.warnings,
    }))
}

/// A row's counts are already final. Every count came from a project in scope.
fn resolve_row(
    row: &mut TagRow,
    dictionaries: &BTreeMap<&str, &Dictionary>,
    lookup: Option<&mut ColorLookup<'_>>,
) -> Option<String> {
    let mut meanings: BTreeMap<Option<&str>, Vec<&str>> = BTreeMap::new();
    let mut colors: Vec<Option<Rgb>> = Vec::with_capacity(row.projects.len());
    for prefix in row.projects.keys() {
        let definition = dictionaries[prefix.as_str()].get(&row.tag);
        meanings
            .entry(definition.map(|definition| definition.meaning.as_str()))
            .or_default()
            .push(prefix);
        colors.push(definition.and_then(|definition| definition.color));
    }
    if meanings.len() > 1 {
        let groups = meanings
            .into_iter()
            .map(|(meaning, prefixes)| {
                let meaning =
                    meaning.map_or_else(|| "unknown".to_owned(), |text| format!("{text:?}"));
                format!("{meaning} ({})", prefixes.join(", "))
            })
            .collect::<Vec<_>>()
            .join(", ");
        return Some(format!(
            "tag {:?} has conflicting meanings: {groups}",
            row.tag
        ));
    }
    if let Some(lookup) = lookup
        && colors.contains(&None)
    {
        let origin = lookup.color(&row.tag, None);
        for color in &mut colors {
            *color = color.or(origin);
        }
    }
    row.meaning = meanings.into_keys().next().flatten().map(str::to_owned);
    if let Some((first, rest)) = colors.split_first()
        && rest.iter().all(|color| color == first)
    {
        row.color = *first;
    }
    None
}

/// Report the dictionary independently of which tags are used on task records.
pub fn definitions(ctx: ReadCtx) -> Result<Output> {
    let Scope::Local(project) = ctx.scope else {
        return Err(Error::Validation(
            "tag definitions require one project".into(),
        ));
    };
    Ok(Output::TagDefinitions(TagDefinitionsOut {
        checked: project.tags.checked,
        definitions: project
            .tags
            .iter()
            .map(|(tag, definition)| TagDefinitionRow {
                tag: tag.to_owned(),
                definition: definition.clone(),
            })
            .collect(),
        warnings: ctx.warnings,
    }))
}

/// Use the tag definition's exact RGB or the readable ID color of a registered origin.
pub(super) struct ColorLookup<'a> {
    registry: &'a Registry,
    origins: BTreeMap<String, Option<Rgb>>,
    warnings: Vec<String>,
}

impl<'a> ColorLookup<'a> {
    pub(super) fn new(registry: &'a Registry) -> Self {
        Self {
            registry,
            origins: BTreeMap::new(),
            warnings: Vec::new(),
        }
    }

    fn color(&mut self, tag: &str, defined: Option<Rgb>) -> Option<Rgb> {
        if defined.is_some() {
            return defined;
        }
        let prefix = tag
            .strip_prefix("from:")
            .filter(|prefix| crate::model::is_valid_prefix(prefix))?;
        if let Some(color) = self.origins.get(prefix) {
            return *color;
        }
        let color = crate::resolve::color_or_warning(self.registry, prefix, &mut self.warnings)
            .map(crate::style::id_color);
        self.origins.insert(prefix.to_owned(), color);
        color
    }

    pub(super) fn for_tags(&mut self, tags: &[String], dictionary: &Dictionary) -> Colors {
        let mut colors = Colors::new();
        for tag in tags {
            let defined = dictionary.get(tag).and_then(|definition| definition.color);
            if let Some(color) = self.color(tag, defined) {
                colors.insert(tag.clone(), color);
            }
        }
        colors
    }

    pub(super) fn into_warnings(self) -> Vec<String> {
        self.warnings
    }
}

/// Project and foreign-claim dictionaries are still the copies opened for this read.
pub(super) fn paint_rows(
    output: &mut Output,
    projects: &[Project],
    registry: &Registry,
    overrides: &BTreeMap<String, &Dictionary>,
) -> Result<()> {
    let dictionaries: BTreeMap<_, _> = projects
        .iter()
        .map(|project| (project.prefix.as_str(), &project.tags))
        .collect();
    let mut lookup = ColorLookup::new(registry);
    output.try_for_tagged_rows(|row| {
        if row.tags.is_empty() {
            return Ok(());
        }
        let id = crate::model::TaskId::parse(&row.id)?;
        let dictionary = overrides
            .get(&row.id)
            .or_else(|| dictionaries.get(id.prefix.as_str()))
            .ok_or_else(|| Error::Validation(format!("no tag dictionary for {}", row.id)))?;
        row.tag_colors = lookup.for_tags(&row.tags, dictionary);
        Ok(())
    })?;
    match output {
        Output::List(out) => out.warnings.extend(lookup.into_warnings()),
        Output::Prime(out) => out.warnings.extend(lookup.into_warnings()),
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_usage_conflicts_keep_an_agreed_meaning_without_a_color() {
        let dictionary = |hex: &str| {
            let text = format!("sample = {{ meaning = 'Agreed.', color = '{hex}' }}");
            Dictionary::load(Some(toml::from_str(&text).unwrap()), "fixture").unwrap()
        };
        let sci = dictionary("#abcdef");
        let fam = dictionary("#123456");
        let mut row = TagRow {
            tag: "sample".into(),
            meaning: None,
            color: None,
            count: 2,
            projects: BTreeMap::from([("fam".into(), 1), ("sci".into(), 1)]),
        };
        assert!(
            resolve_row(
                &mut row,
                &BTreeMap::from([("fam", &fam), ("sci", &sci)]),
                None
            )
            .is_none()
        );
        assert_eq!(row.meaning.as_deref(), Some("Agreed."));
        assert_eq!(row.color, None);
        assert!(
            resolve_row(
                &mut row,
                &BTreeMap::from([("fam", &sci), ("sci", &sci)]),
                None
            )
            .is_none()
        );
        assert_eq!(row.color, Rgb::parse_hex("#abcdef"));
    }
}
