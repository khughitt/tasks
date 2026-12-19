//! One selection over record fields for the read commands that filter
//! (docs/user-guide.md). Repeats of one field widen (any of
//! them), except `--tag` and `--need` require every value and `--exclude-tag`
//! rejects any match. Different fields narrow; each command keeps its own
//! default status pool unless an explicit `--status` replaces it here.

use std::collections::HashSet;

use time::OffsetDateTime;

use crate::claims::ClaimSnapshot;
use crate::cli::FilterArgs;
use crate::error::{Error, Result};
use crate::model::{Complexity, Origin, Process, Size, Status, Task, TaskId};
use crate::output::ParkedRow;
use crate::registry::Registry;
use crate::shorthand::Shorthand;
use crate::when::{PoolOverride, TimeMode, TimeWindow};

/// The flag value that selects a record whose field is unset.
pub const NONE: &str = "none";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ParentFilter {
    None,
    Id(TaskId),
}

pub(crate) fn validate_parent_under(parent: Option<&str>, under: Option<&str>) -> Result<()> {
    if parent == Some(NONE) && under.is_some() {
        return Err(Error::Validation(
            "--parent none cannot be combined with --under: descendants always have a parent"
                .into(),
        ));
    }
    Ok(())
}

#[derive(Debug, Default)]
pub struct TaskFilter {
    statuses: Vec<Status>,
    priorities: Vec<u8>,
    min_priority: Option<u8>,
    time: Option<TimeWindow>,
    sizes: Vec<Option<Size>>,
    complexities: Vec<Option<Complexity>>,
    processes: Vec<Option<Process>>,
    origins: Vec<Option<Origin>>,
    tags: Vec<String>,
    excluded_tags: Vec<String>,
    needs: Vec<String>,
    owner: Option<String>,
    source: Option<String>,
    parent: Option<ParentFilter>,
    parallel: bool,
    needs_review: bool,
    under: Option<TaskId>,
    /// `under`'s descendants, filled from the scan by `resolve_under`.
    subtree: Option<HashSet<TaskId>>,
}

/// What the filter reads from a record, whichever row type carries it.
pub struct Fields<'a> {
    /// Canonical, so `--under` matches a retired spelling too.
    pub id: TaskId,
    pub status: Status,
    pub priority: u8,
    pub created: &'a str,
    pub updated: &'a str,
    pub completed: Option<&'a str>,
    pub closed: Option<&'a str>,
    pub size: Option<Size>,
    /// The effective rating: the record's or a shared escalation's, whichever is higher.
    pub complexity: Option<Complexity>,
    pub process: Option<Process>,
    pub origin: Option<Origin>,
    pub tags: &'a [String],
    pub needs: &'a [String],
    pub owner: Option<&'a str>,
    pub source: Option<&'a str>,
    /// Canonical, so a retired prefix and its live one compare equal.
    pub parent: Option<TaskId>,
    pub parallel: bool,
    pub needs_review: bool,
}

fn optional<T>(value: &str, parse: impl Fn(&str) -> Result<T>) -> Result<Option<T>> {
    if value == NONE {
        Ok(None)
    } else {
        parse(value).map(Some)
    }
}

fn any_of<T: PartialEq>(wanted: &[T], value: &T) -> bool {
    wanted.is_empty() || wanted.contains(value)
}

impl TaskFilter {
    /// Fallible: clap has refused unknown enum values already, but `--parent` is free
    /// text and fails `invalid_id` here, before any scan.
    pub fn parse(
        args: &FilterArgs,
        statuses: &[String],
        registry: &Registry,
        shorthand: &Shorthand,
        now: OffsetDateTime,
    ) -> Result<TaskFilter> {
        validate_parent_under(args.parent.as_deref(), args.under.as_deref())?;
        Ok(TaskFilter {
            statuses: statuses
                .iter()
                .map(|status| Status::parse(status))
                .collect::<Result<_>>()?,
            priorities: args.priority.priorities.clone(),
            min_priority: args.priority.min_priority,
            time: TimeWindow::resolve(
                args.time.since,
                args.time.until,
                args.time.date_field.as_deref(),
                now,
            )?,
            sizes: args
                .sizes
                .iter()
                .map(|value| optional(value, Size::parse))
                .collect::<Result<_>>()?,
            complexities: args
                .complexities
                .iter()
                .map(|value| optional(value, Complexity::parse))
                .collect::<Result<_>>()?,
            processes: args
                .processes
                .iter()
                .map(|value| optional(value, Process::parse))
                .collect::<Result<_>>()?,
            origins: args
                .origins
                .iter()
                .map(|value| optional(value, Origin::parse))
                .collect::<Result<_>>()?,
            tags: args.tags.clone(),
            excluded_tags: args.excluded_tags.clone(),
            needs: args.needs.clone(),
            owner: args.owner.clone(),
            source: args.source.clone(),
            parent: args
                .parent
                .as_deref()
                .map(|value| {
                    optional(value, |id| {
                        crate::commands::parse_id(registry, shorthand, id)
                    })
                    .map(|id| id.map_or(ParentFilter::None, ParentFilter::Id))
                })
                .transpose()?,
            parallel: args.parallel,
            needs_review: args.needs_review,
            under: args
                .under
                .as_deref()
                .map(|id| crate::commands::parse_id(registry, shorthand, id))
                .transpose()?,
            subtree: None,
        })
    }

    /// The explicit `--status` set; empty means the command's default pool applies.
    pub fn statuses(&self) -> &[Status] {
        &self.statuses
    }

    pub(crate) fn validate_time_mode(&self, mode: TimeMode) -> Result<PoolOverride> {
        self.time.map_or(Ok(PoolOverride::Default), |time| {
            time.validate_for_mode(mode, &self.statuses)
        })
    }

    /// `--under` names a task in scope; its descendants at any depth, never itself, are
    /// what the filter keeps. Runs once the scan exists, before any `matches`; a no-op
    /// without `--under`.
    pub fn resolve_under(
        &mut self,
        hierarchy: &crate::hierarchy::HierarchyView<'_>,
        registry: &Registry,
    ) -> Result<()> {
        let Some(under) = &self.under else {
            return Ok(());
        };
        if hierarchy.get(under).is_none() {
            return Err(Error::TaskNotFound(under.to_string()));
        }
        self.subtree = Some(
            hierarchy
                .descendants(under)
                .into_iter()
                .map(|task| registry.canonical_id(&task.id))
                .collect(),
        );
        Ok(())
    }

    /// No field is constrained.
    pub fn is_empty(&self) -> bool {
        self.statuses.is_empty()
            && self.priorities.is_empty()
            && self.min_priority.is_none()
            && self.time.is_none()
            && self.sizes.is_empty()
            && self.complexities.is_empty()
            && self.processes.is_empty()
            && self.origins.is_empty()
            && self.tags.is_empty()
            && self.excluded_tags.is_empty()
            && self.needs.is_empty()
            && self.owner.is_none()
            && self.source.is_none()
            && self.parent.is_none()
            && !self.parallel
            && !self.needs_review
            && self.under.is_none()
    }

    pub fn matches(&self, fields: &Fields) -> bool {
        any_of(&self.statuses, &fields.status)
            && any_of(&self.priorities, &fields.priority)
            && self
                .min_priority
                .is_none_or(|min_priority| fields.priority <= min_priority)
            && self.time.is_none_or(|time| {
                time.matches(
                    fields.status,
                    fields.created,
                    fields.updated,
                    fields.completed,
                    fields.closed,
                )
            })
            && any_of(&self.sizes, &fields.size)
            && any_of(&self.complexities, &fields.complexity)
            && any_of(&self.processes, &fields.process)
            && any_of(&self.origins, &fields.origin)
            && self.tags.iter().all(|tag| fields.tags.contains(tag))
            && !self
                .excluded_tags
                .iter()
                .any(|tag| fields.tags.contains(tag))
            && self.needs.iter().all(|need| fields.needs.contains(need))
            && self
                .owner
                .as_deref()
                .is_none_or(|owner| fields.owner == Some(owner))
            && self
                .source
                .as_deref()
                .is_none_or(|source| fields.source == Some(source))
            && match &self.parent {
                Some(ParentFilter::None) => fields.parent.is_none(),
                Some(ParentFilter::Id(parent)) => fields.parent.as_ref() == Some(parent),
                None => true,
            }
            && (!self.parallel || fields.parallel)
            && (!self.needs_review || fields.needs_review)
            && match (&self.under, &self.subtree) {
                (None, _) => true,
                (Some(_), Some(subtree)) => subtree.contains(&fields.id),
                (Some(under), None) => {
                    unreachable!("--under {under} is resolved against the scan before matching")
                }
            }
    }
}

impl<'a> Fields<'a> {
    pub fn of_task(
        task: &'a Task,
        hierarchy: &crate::hierarchy::HierarchyView<'_>,
        deps: &crate::review::Deps,
        claims: &ClaimSnapshot,
        registry: &Registry,
        now: OffsetDateTime,
    ) -> Fields<'a> {
        let id = registry.canonical_id(&task.id);
        let child_count = hierarchy.child_count(&id);
        Fields {
            id,
            status: task.status,
            priority: task.priority,
            created: &task.created,
            updated: &task.updated,
            completed: task.completed.as_deref(),
            closed: task.closed.as_deref(),
            size: task.size,
            complexity: crate::complexity::effective(task, claims),
            process: task.process,
            origin: task.origin,
            tags: &task.tags,
            needs: &task.needs,
            owner: task.owner.as_deref(),
            source: task.source.as_deref(),
            parent: task
                .parent
                .as_ref()
                .map(|parent| registry.canonical_id(parent)),
            parallel: task.parallel,
            needs_review: crate::review::state(task, child_count, deps, now).is_some(),
        }
    }

    /// None for an unresolved park: it has no record to match.
    pub fn of_row(row: &'a ParkedRow, registry: &Registry) -> Option<Fields<'a>> {
        Some(Fields {
            id: registry.canonical_id(&TaskId::parse(&row.id).ok()?),
            status: row.status?,
            priority: row.priority?,
            created: row.created.as_deref()?,
            updated: row.updated.as_deref()?,
            completed: row.completed.as_deref(),
            closed: None,
            size: row.size,
            complexity: crate::complexity::higher(
                row.complexity,
                row.escalation.as_ref().map(|escalation| escalation.level),
            ),
            process: row.process,
            origin: row.origin,
            tags: &row.tags,
            needs: &row.needs,
            owner: row.owner.as_deref(),
            source: row.source.as_deref(),
            parent: row
                .parent
                .as_deref()
                .and_then(|parent| TaskId::parse(parent).ok())
                .map(|id| registry.canonical_id(&id)),
            parallel: row.parallel,
            needs_review: row.needs_review?,
        })
    }
}

#[derive(Debug)]
pub(crate) enum TextMatch {
    Substring,
    WholeWord,
}

/// A literal phrase matched against lowercased text.
#[derive(Debug)]
pub(crate) struct TextQuery {
    phrase: String,
    mode: TextMatch,
}

impl TextQuery {
    pub(crate) fn parse(query: &str, mode: TextMatch) -> Result<Self> {
        if query.trim().is_empty() {
            return Err(Error::Validation("search query must not be empty".into()));
        }
        Ok(Self {
            phrase: query.to_lowercase(),
            mode,
        })
    }

    pub(crate) fn matches(&self, task: &Task) -> bool {
        let matches_field = |text: &str| self.matches_field(text);
        self.matches_text(&task.title, &task.body)
            || task.long_title.as_deref().is_some_and(matches_field)
            || task.tldr.as_deref().is_some_and(matches_field)
    }

    /// The same match over any title and body: `docs --search` reads documents with it.
    pub(crate) fn matches_text(&self, title: &str, body: &str) -> bool {
        self.matches_field(title) || self.matches_field(body)
    }

    pub(crate) fn matches_field(&self, text: &str) -> bool {
        let text = text.to_lowercase();
        match self.mode {
            TextMatch::Substring => text.contains(&self.phrase),
            TextMatch::WholeWord => {
                let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
                let boundaries = text
                    .char_indices()
                    .filter_map(|(offset, ch)| (!is_word(ch)).then_some(offset + ch.len_utf8()));
                std::iter::once(0).chain(boundaries).any(|start| {
                    text[start..]
                        .strip_prefix(&self.phrase)
                        .is_some_and(|after| !after.starts_with(is_word))
                })
            }
        }
    }
}

/// A parent ID must name a task in scope. `named_elsewhere` admits one that only a row
/// outside the scan names (a parked row read from another checkout).
pub fn check_parent(
    filter: &TaskFilter,
    all: &[Task],
    named_elsewhere: impl Fn(&TaskId) -> bool,
) -> Result<()> {
    match &filter.parent {
        Some(ParentFilter::Id(parent))
            if !all.iter().any(|task| task.id == *parent) && !named_elsewhere(parent) =>
        {
            Err(Error::TaskNotFound(parent.to_string()))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_TAGS: &[String] = &[];

    fn fields() -> Fields<'static> {
        Fields {
            id: TaskId::parse("xx-000001").unwrap(),
            status: Status::Todo,
            priority: 2,
            created: "2026-12-08T00:00:00Z",
            updated: "2026-12-08T00:00:00Z",
            completed: None,
            closed: None,
            size: Some(Size::S),
            complexity: Some(Complexity::Mid),
            process: None,
            origin: None,
            tags: NO_TAGS,
            needs: &[],
            owner: None,
            source: None,
            parent: None,
            parallel: false,
            needs_review: false,
        }
    }

    #[test]
    fn a_text_query_refuses_empty_and_blank_phrases() {
        for query in ["", "   ", "\t\n"] {
            let error = TextQuery::parse(query, TextMatch::Substring).unwrap_err();
            assert_eq!(error.kind(), "validation", "{query:?}");
        }
    }

    #[test]
    fn an_empty_filter_matches_everything() {
        let filter = TaskFilter::default();
        assert!(filter.is_empty());
        assert!(filter.matches(&fields()));
    }

    #[test]
    fn parent_none_matches_only_unparented_and_marks_filter_non_empty() {
        let filter = TaskFilter {
            parent: Some(ParentFilter::None),
            ..TaskFilter::default()
        };
        assert!(!filter.is_empty());
        assert!(filter.matches(&fields()));
        let child = Fields {
            parent: Some(TaskId::parse("xx-000002").unwrap()),
            ..fields()
        };
        assert!(!filter.matches(&child));
    }

    #[test]
    fn parent_none_with_under_is_rejected_at_parse() {
        let args = FilterArgs {
            parent: Some("none".into()),
            under: Some("xx-000001".into()),
            ..FilterArgs::default()
        };
        let err = TaskFilter::parse(
            &args,
            &[],
            &Registry::default(),
            &Shorthand::new("/".into()),
            OffsetDateTime::now_utc(),
        )
        .unwrap_err();
        assert_eq!(err.kind(), "validation");
    }

    #[test]
    fn repeats_widen_and_fields_narrow() {
        let filter = TaskFilter {
            priorities: vec![0, 2],
            sizes: vec![Some(Size::M), Some(Size::S)],
            ..TaskFilter::default()
        };
        assert!(!filter.is_empty());
        assert!(filter.matches(&fields()));
        let narrower = TaskFilter {
            priorities: vec![2],
            sizes: vec![Some(Size::M)],
            ..TaskFilter::default()
        };
        assert!(!narrower.matches(&fields()));
    }

    #[test]
    fn a_repeated_value_selects_as_once() {
        let twice = TaskFilter {
            sizes: vec![Some(Size::S), Some(Size::S)],
            ..TaskFilter::default()
        };
        let once = TaskFilter {
            sizes: vec![Some(Size::S)],
            ..TaskFilter::default()
        };
        assert_eq!(twice.matches(&fields()), once.matches(&fields()));
        assert!(twice.matches(&fields()));
    }

    #[test]
    fn none_selects_unset_alone_or_mixed() {
        let unassessed = TaskFilter {
            processes: vec![None],
            ..TaskFilter::default()
        };
        assert!(unassessed.matches(&fields()));
        let mixed = TaskFilter {
            processes: vec![Some(Process::Direct), None],
            ..TaskFilter::default()
        };
        assert!(mixed.matches(&fields()));
        let set_only = TaskFilter {
            processes: vec![Some(Process::Direct)],
            ..TaskFilter::default()
        };
        assert!(!set_only.matches(&fields()));
    }

    #[test]
    fn needs_are_all_of_like_tags() {
        let needs = vec!["quiet".to_string(), "owner".to_string()];
        let needy = Fields {
            needs: &needs,
            ..fields()
        };
        let one = TaskFilter {
            needs: vec!["quiet".into()],
            ..TaskFilter::default()
        };
        assert!(!one.is_empty());
        assert!(one.matches(&needy));
        assert!(!one.matches(&fields()));
        let both = TaskFilter {
            needs: vec!["quiet".into(), "owner".into()],
            ..TaskFilter::default()
        };
        assert!(both.matches(&needy));
        let extra = TaskFilter {
            needs: vec!["quiet".into(), "gpu".into()],
            ..TaskFilter::default()
        };
        assert!(!extra.matches(&needy));
    }

    #[test]
    fn tags_are_all_of_and_scalars_are_exact() {
        let tags = vec!["cli".to_string(), "picker".to_string()];
        let tagged = Fields {
            tags: &tags,
            owner: Some("keith"),
            parallel: true,
            ..fields()
        };
        let both = TaskFilter {
            tags: vec!["cli".into(), "picker".into()],
            owner: Some("keith".into()),
            parallel: true,
            ..TaskFilter::default()
        };
        assert!(both.matches(&tagged));
        let extra = TaskFilter {
            tags: vec!["cli".into(), "docs".into()],
            ..TaskFilter::default()
        };
        assert!(!extra.matches(&tagged));
        let parallel = TaskFilter {
            parallel: true,
            ..TaskFilter::default()
        };
        assert!(!parallel.matches(&fields()));
    }

    #[test]
    fn an_escalation_above_the_record_is_the_rating_matched() {
        // of_task reads complexity::effective; this pins the same rule of_row uses.
        assert_eq!(
            crate::complexity::higher(None, Some(Complexity::High)),
            Some(Complexity::High)
        );
        let escalated = Fields {
            complexity: crate::complexity::higher(Some(Complexity::Mid), Some(Complexity::High)),
            ..fields()
        };
        let high = TaskFilter {
            complexities: vec![Some(Complexity::High)],
            ..TaskFilter::default()
        };
        let none = TaskFilter {
            complexities: vec![None],
            ..TaskFilter::default()
        };
        assert!(high.matches(&escalated));
        assert!(!none.matches(&escalated));
    }

    #[test]
    fn an_unresolved_park_row_has_no_fields() {
        let park = crate::claims::Park {
            owner: "o".into(),
            session: "s:a".into(),
            host: "h".into(),
            worktree: "/w".into(),
            at: "2026-09-30T00:00:00Z".into(),
            next_step: "n".into(),
            waiting_on: crate::claims::WaitingOn::Agent,
            reason: None,
            needs: None,
            conditions: None,
            pins: Vec::new(),
            minutes: None,
            decision_id: None,
            awaited_decision: None,
            title: "T".into(),
        };
        let row = ParkedRow::unresolved("sci-ffffff", &park, None);
        assert!(Fields::of_row(&row, &Registry::default()).is_none());
    }
}
