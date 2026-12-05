use super::ReadCtx;
use crate::error::{Error, Result};
use crate::model::Status;
use crate::output::{Output, TagDefinitionRow, TagDefinitionsOut, TagRow, TagsOut};
use crate::scope::Scope;
use std::collections::{BTreeMap, BTreeSet};

/// The local project's entry, or the first registered project's under a registry-wide
/// scope.
fn meaning_of(scope: &Scope, tag: &str) -> Option<String> {
    let projects: Vec<&crate::repo::Project> = match scope {
        Scope::Local(project) => vec![project.as_ref()],
        Scope::All { projects, .. } => projects.iter().collect(),
    };
    projects.into_iter().find_map(|project| {
        project
            .tags
            .get(tag)
            .map(|definition| definition.meaning.clone())
    })
}

/// Tag frequencies over open tasks, or over the given statuses: how many tasks carry
/// each tag. Visibility only: this is how a shared vocabulary would be chosen, not
/// enforced.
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
                meaning: meaning_of(&ctx.scope, tag),
                count: 0,
                projects: BTreeMap::new(),
            });
            row.count += 1;
            *row.projects.entry(task.id.prefix.clone()).or_default() += 1;
        }
    }
    let mut tags: Vec<TagRow> = rows.into_values().collect();
    tags.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.tag.cmp(&b.tag)));
    Ok(Output::Tags(TagsOut {
        tags,
        warnings: ctx.warnings,
    }))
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
