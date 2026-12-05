use super::ReadCtx;
use crate::error::{Error, Result};
use crate::model::Status;
use crate::output::{Output, TagDefinitionRow, TagDefinitionsOut, TagRow, TagsOut};
use crate::palette::Rgb;
use crate::scope::Scope;
use crate::tags::Dictionary;
use std::collections::{BTreeMap, BTreeSet};

/// Tag frequencies over the selection, with meanings from the projects that use each tag.
pub fn run(mut ctx: ReadCtx, statuses: Vec<String>) -> Result<Output> {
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
    for row in rows.values_mut() {
        if let Some(warning) = resolve_row(row, &dictionaries) {
            ctx.warnings.push(warning);
        }
    }
    let mut tags: Vec<TagRow> = rows.into_values().collect();
    tags.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.tag.cmp(&b.tag)));
    Ok(Output::Tags(TagsOut {
        tags,
        warnings: ctx.warnings,
    }))
}

/// A row's counts are already final. Every count came from a project in scope.
fn resolve_row(row: &mut TagRow, dictionaries: &BTreeMap<&str, &Dictionary>) -> Option<String> {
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
        assert!(resolve_row(&mut row, &BTreeMap::from([("fam", &fam), ("sci", &sci)])).is_none());
        assert_eq!(row.meaning.as_deref(), Some("Agreed."));
        assert_eq!(row.color, None);
        assert!(resolve_row(&mut row, &BTreeMap::from([("fam", &sci), ("sci", &sci)])).is_none());
        assert_eq!(row.color, Rgb::parse_hex("#abcdef"));
    }
}
