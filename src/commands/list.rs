//! `tasks list` and `tasks search` command handlers.

use super::ReadCtx;
use super::actions::{Actions, Observation};
use super::select::{
    LinkFilter, SelectedRow, SelectionFields, SelectionOrder, rank_and_limit, resolve_dependency,
    review_deps, select_tasks,
};
use crate::claims::WaitingOn;
use crate::cli::ListArgs;
use crate::error::Result;
use crate::filter::{Fields, TaskFilter, TextQuery, check_parent};
use crate::model::{Task, TaskId};
use crate::output::{
    DateColumn, ListOut, Output, ParkedOut, ParkedRow, ProjectSection, RankEvidence, SearchMatch,
};
use crate::query::SortKey;
use crate::registry::Registry;
use crate::repo::Project;
use crate::when::TimeMode;
use std::collections::{BTreeMap, BTreeSet};
use time::OffsetDateTime;

pub(super) enum Search {
    Literal(TextQuery),
    Ranked(String),
}

pub(super) fn list(
    ctx: ReadCtx,
    args: ListArgs,
    search: Option<Search>,
    paint_tags: bool,
) -> Result<Output> {
    list_at(ctx, args, search, paint_tags, OffsetDateTime::now_utc())
}

struct NarrowedScan {
    tasks: Vec<Task>,
    unsupported: Vec<crate::entries::FutureRecord>,
    report: crate::activity::focus::TopProjects,
}

/// Rank every reachable non-retired project in `ctx.scope` by distinct recent sessions
/// (half-life 5 d, no spread) from one scan and clock, then narrow `ctx.scope` to the top
/// `limit` projects before any task filter or text match runs.
fn narrow_top_projects(
    ctx: &mut ReadCtx,
    limit: usize,
    now: OffsetDateTime,
) -> Result<NarrowedScan> {
    let (per_project, unsupported) = ctx.scope.scan_each_mixed()?;
    let mut ranked: Vec<(String, f64, Vec<Task>)> = per_project
        .into_iter()
        .map(|(project, tasks)| {
            let score = crate::activity::focus::ProjectScore::of_tasks(&tasks, now).score;
            (project.prefix.clone(), score, tasks)
        })
        .collect();
    ranked.sort_by(|a, b| crate::activity::focus::cmp_project_score(a.1, &a.0, b.1, &b.0));
    let eligible = ranked.len();
    let chosen: Vec<_> = ranked.into_iter().take(limit).collect();
    let selected: Vec<String> = chosen.iter().map(|(prefix, _, _)| prefix.clone()).collect();
    let keep: BTreeSet<String> = selected.iter().cloned().collect();
    let excluded = eligible - selected.len();
    let mut by_prefix: BTreeMap<String, Vec<Task>> = chosen
        .into_iter()
        .map(|(prefix, _, tasks)| (prefix, tasks))
        .collect();
    ctx.scope.retain_projects(&keep);
    let mut tasks = Vec::new();
    for project in ctx.scope.projects() {
        if let Some(project_tasks) = by_prefix.remove(&project.prefix) {
            tasks.extend(project_tasks);
        }
    }
    Ok(NarrowedScan {
        tasks,
        unsupported,
        report: crate::activity::focus::TopProjects::new(limit, selected, excluded),
    })
}

fn list_at(
    mut ctx: ReadCtx,
    args: ListArgs,
    search: Option<Search>,
    paint_tags: bool,
    now: OffsetDateTime,
) -> Result<Output> {
    let (text, ranked) = match search {
        None => (None, None),
        Some(Search::Literal(text)) => (Some(text), None),
        Some(Search::Ranked(query)) => (None, Some(query)),
    };
    let ListArgs {
        actions,
        pending,
        plan,
        reference,
        statuses,
        filter,
        sort,
        reverse,
        by_project,
        parked,
        waiting_on,
        periodic,
        deferred,
        limit,
        top_projects,
        scope: _,
    } = args;
    let focused = sort == "focus";
    let mut filter = TaskFilter::parse(&filter, &statuses, &ctx.registry, &ctx.shorthand, now)?;
    let mode = if parked || pending || deferred {
        TimeMode::OpenOnly
    } else if periodic {
        TimeMode::Periodic
    } else {
        TimeMode::List
    };
    let pool_override = filter.validate_time_mode(mode)?;
    let links = LinkFilter { plan, reference };
    let narrowed = top_projects
        .map(|n| narrow_top_projects(&mut ctx, n, now))
        .transpose()?;
    if pending {
        return list_pending(ctx, filter, text.as_ref(), links, limit, narrowed, now);
    }
    if parked {
        let waiting_on = waiting_on.as_deref().map(WaitingOn::parse).transpose()?;
        return list_parked(
            ctx,
            filter,
            waiting_on,
            text.as_ref(),
            links,
            limit,
            actions,
            by_project,
            narrowed,
            now,
        );
    }
    let (all, claims, top_projects_report) = match narrowed {
        Some(narrowed) => {
            crate::entries::warn_unsupported(&mut ctx.warnings, &narrowed.unsupported);
            let claims = ctx.finish_scan_with_claims_at(&narrowed.tasks, now, ranked.is_none())?;
            (narrowed.tasks, claims, Some(narrowed.report))
        }
        None => {
            let (all, claims) = if ranked.is_some() {
                ctx.observe_with_claims_at(now)?
            } else {
                ctx.scan_with_claims_at(now)?
            };
            (all, claims, None)
        }
    };
    let prefixes = ctx.scope.prefixes();
    let hierarchy = crate::hierarchy::view_of(&all, &prefixes, &ctx.registry);
    check_parent(&filter, &all, |_| false)?;
    filter.resolve_under(&hierarchy, &ctx.registry)?;
    let deps = review_deps(&mut ctx, &all)?;
    let pool = all.iter().filter(|task| {
        (!periodic || task.every.is_some())
            && (!deferred || task.defer.is_some())
            && pool_override.includes(
                task.status,
                !filter.statuses().is_empty() || periodic || task.status.is_open(),
            )
            && links.matches(task)
    });
    let activity = crate::activity::Scan::new(&all, &ctx.registry, now);
    let mut membership =
        focused.then(|| crate::membership::Membership::new(&ctx.registry, &prefixes, &all));
    let order = if let Some(membership) = &mut membership {
        SelectionOrder::Focus(membership)
    } else if periodic {
        SelectionOrder::Periodic
    } else if deferred {
        SelectionOrder::Deferred
    } else {
        SelectionOrder::List(SortKey::parse(&sort)?)
    };
    let date = match order {
        SelectionOrder::List(key) => key.date_column(),
        SelectionOrder::Periodic | SelectionOrder::Deferred => DateColumn::Due,
        _ => DateColumn::Updated,
    };
    let mut focus = None;
    let mut warnings = Vec::new();
    let scan = SelectionFields {
        hierarchy: &hierarchy,
        deps: &deps,
        claims: &claims,
        registry: &ctx.registry,
        now,
    };
    let mut warn = |task: &Task| -> Result<()> {
        for dependency in &task.depends {
            if resolve_dependency(&ctx, &all, dependency)?.is_none() {
                warnings.push(format!(
                    "{}: dependency {dependency} is unreachable",
                    task.id
                ));
            }
        }
        Ok(())
    };
    let selected = if let Some(query) = ranked {
        // Every filtered task is in the corpus; only a returned hit reports dependencies.
        let corpus = select_tasks(&scan, pool, &filter, None, |_| Ok(()))?;
        let documents = corpus
            .iter()
            .map(|row| crate::ranking::Document::from(row.task));
        let hits = crate::ranking::rank(&query, &query, documents);
        let mut rows = Vec::new();
        for hit in hits.into_iter().take(limit.unwrap_or(5)) {
            let SelectedRow { task, deps, .. } = corpus[hit.index];
            warn(task)?;
            rows.push(SelectedRow {
                task,
                deps,
                evidence: Some(RankEvidence::Search(SearchMatch {
                    score: hit.score,
                    matched_fields: hit.matched_fields,
                })),
            });
        }
        rows
    } else {
        let mut rows = select_tasks(&scan, pool, &filter, text.as_ref(), warn)?;
        focus = rank_and_limit(
            &mut rows,
            order,
            reverse,
            limit,
            &activity,
            &ctx.registry,
            now,
        )?;
        rows
    };
    ctx.warnings.extend(warnings);
    if let Some(mut membership) = membership {
        for warning in membership.take_warnings() {
            if !ctx.warnings.contains(&warning) {
                ctx.warnings.push(warning);
            }
        }
    }
    let mut projection = actions.then(|| {
        Actions::new(
            Observation {
                registry: &ctx.registry,
                host: &ctx.host,
                projects: ctx.scope.projects(),
                scan: &all,
                claims: &claims,
                now,
            },
            &hierarchy,
        )
    });
    let colors = ctx.project_colors();
    let sections = by_project.then(|| {
        project_sections(
            selected.iter().map(|row| row.task.id.to_string()),
            &ctx.registry,
            &colors,
        )
    });
    let mut out = Output::List(ListOut {
        top_projects: top_projects_report,
        sample: None,
        tasks: selected
            .iter()
            .map(|row| {
                let mut summary = row.summary(&hierarchy, Some(&claims), &ctx.registry, now);
                if let Some(projection) = &mut projection {
                    summary.actions = Some(projection.explain(row.task, summary.review_reason));
                }
                summary
            })
            .collect(),
        halts: vec![],
        warnings: ctx.warnings,
        date,
        focus,
        sections,
    });
    out.paint_projects(&colors);
    out.paint_activity(&activity.colors());
    if paint_tags {
        super::tags::paint_rows(
            &mut out,
            ctx.scope.projects(),
            &ctx.registry,
            &BTreeMap::new(),
        )?;
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn list_pending(
    mut ctx: ReadCtx,
    mut filter: TaskFilter,
    text: Option<&TextQuery>,
    links: LinkFilter,
    limit: Option<usize>,
    narrowed: Option<NarrowedScan>,
    now: OffsetDateTime,
) -> Result<Output> {
    let (all, unsupported, top_projects_report) = match narrowed {
        Some(narrowed) => (narrowed.tasks, narrowed.unsupported, Some(narrowed.report)),
        None => {
            let (all, unsupported) = ctx.scope.scan_mixed()?;
            (all, unsupported, None)
        }
    };
    let mut unavailable_set: BTreeSet<String> =
        ctx.scope.unavailable_members().into_iter().collect();
    unavailable_set.extend(unsupported.iter().map(|future| {
        let prefix = ctx.registry.canonical_prefix(&future.id.prefix);
        prefix.to_string()
    }));
    crate::entries::warn_unsupported(&mut ctx.warnings, &unsupported);
    let observed_at = crate::time::format(now);
    let prefixes = ctx.scope.prefixes();
    let mut claims = crate::claims::ClaimSnapshot::load_at(prefixes.iter(), now)?;
    claims.repair_resolved_parks(&all, &mut ctx.warnings);
    claims.evaluate_park_validities(&ctx.registry, &crate::claims::hostname());
    let hierarchy = crate::hierarchy::view_of(&all, &prefixes, &ctx.registry);
    check_parent(&filter, &all, |_| false)?;
    filter.resolve_under(&hierarchy, &ctx.registry)?;
    let deps = review_deps(&mut ctx, &all)?;

    let fields = SelectionFields {
        hierarchy: &hierarchy,
        deps: &deps,
        claims: &claims,
        registry: &ctx.registry,
        now,
    };
    let matched: Vec<&Task> = all
        .iter()
        .filter(|task| {
            task.status.is_open() && links.matches(task) && fields.matches_text(task, &filter, text)
        })
        .collect();

    let needs_dependents = matched
        .iter()
        .any(|task| !crate::decisions::actionable_open_decisions(task).is_empty());
    let local_refs: Vec<&Project> = ctx.scope.projects().iter().collect();
    let dependents = needs_dependents
        .then(|| crate::decisions::DependentsIndex::build(&ctx.registry, &local_refs));

    let mut items: Vec<crate::output::PendingItem> = Vec::new();
    for task in matched {
        let canonical = ctx.registry.canonical_id(&task.id);
        let task_ref = crate::output::PendingTaskRef {
            id: canonical.to_string(),
            title: task.title.clone(),
            long_title: task.long_title.clone(),
            tldr: task.tldr.clone(),
            status: task.status,
            project: canonical.prefix.clone(),
        };

        // 1. Named open decisions (format 2+).
        for (entry, data) in crate::decisions::actionable_open_decisions(task) {
            let dep_idx = dependents
                .as_ref()
                .expect("built when open decisions exist");
            let decision = crate::decisions::logical_decision(
                task,
                entry,
                data,
                &ctx.registry,
                dep_idx,
                &observed_at,
            );
            let opened_at = Some(entry.at.clone());
            let age_seconds = crate::decisions::age_seconds(opened_at.as_deref(), now);
            items.push(crate::output::PendingItem::Decision {
                task: task_ref.clone(),
                opened_at,
                age_seconds,
                decision: Box::new(decision),
            });
        }

        // 2. Format-1 latest-note proposal segment.
        if let Some(proposal) = crate::proposal::pending(task) {
            let opened_at = task.notes.last().map(|n| n.at.clone());
            let age_seconds = crate::decisions::age_seconds(opened_at.as_deref(), now);
            items.push(crate::output::PendingItem::LegacyWait {
                task: task_ref.clone(),
                opened_at,
                age_seconds,
                source: "latest_note",
                host: None,
                reason: None,
                text: Some(proposal.to_string()),
            });
        }

        // 3. Format-1 awaiting_user flag.
        if task.format == 1 && task.awaiting_user {
            let (opened_at, question_text) = crate::decisions::awaiting_user_evidence(task);
            let age_seconds = crate::decisions::age_seconds(opened_at.as_deref(), now);
            items.push(crate::output::PendingItem::LegacyWait {
                task: task_ref.clone(),
                opened_at,
                age_seconds,
                source: "awaiting_user",
                host: None,
                reason: None,
                text: question_text,
            });
        }

        // 4. Unlinked legacy user request parks (review, decision, approval).
        if let Some(park) = claims.park(&task.id)
            && park.waiting_on == WaitingOn::User
            && park.decision_id.is_none()
            && let Some(reason) = park.reason
            && matches!(
                reason,
                crate::claims::Reason::Review
                    | crate::claims::Reason::Decision
                    | crate::claims::Reason::Approval
            )
        {
            let opened_at = Some(park.at.clone());
            let age_seconds = crate::decisions::age_seconds(opened_at.as_deref(), now);
            items.push(crate::output::PendingItem::LegacyWait {
                task: task_ref.clone(),
                opened_at,
                age_seconds,
                source: "park",
                host: Some(park.host.clone()),
                reason: Some(reason.as_str().to_string()),
                text: Some(park.next_step.clone()),
            });
        }
    }

    // Sort oldest first (unknown timestamps last), then task id, discriminator,
    // and decision UUID or (legacy source, host).
    fn pending_sort_key(item: &crate::output::PendingItem) -> (bool, &str, &str, u8, &str, &str) {
        match item {
            crate::output::PendingItem::Decision {
                task,
                opened_at,
                decision,
                ..
            } => (
                opened_at.is_none(),
                opened_at.as_deref().unwrap_or(""),
                task.id.as_str(),
                0u8,
                decision.id.as_str(),
                "",
            ),
            crate::output::PendingItem::LegacyWait {
                task,
                opened_at,
                source,
                host,
                ..
            } => (
                opened_at.is_none(),
                opened_at.as_deref().unwrap_or(""),
                task.id.as_str(),
                1u8,
                *source,
                host.as_deref().unwrap_or(""),
            ),
        }
    }
    items.sort_by(|a, b| pending_sort_key(a).cmp(&pending_sort_key(b)));

    if let Some(limit) = limit {
        items.truncate(limit);
    }

    let unavailable_projects: Vec<String> = unavailable_set.into_iter().collect();
    let complete = unavailable_projects.is_empty();
    Ok(Output::Pending(crate::output::PendingOut {
        top_projects: top_projects_report,
        observed_at,
        coverage: crate::output::PendingCoverage {
            complete,
            unavailable_projects,
        },
        items,
        warnings: ctx.warnings,
    }))
}

#[allow(clippy::too_many_arguments)]
fn list_parked(
    mut ctx: ReadCtx,
    mut filter: TaskFilter,
    waiting_on: Option<WaitingOn>,
    text: Option<&TextQuery>,
    links: LinkFilter,
    limit: Option<usize>,
    actions: bool,
    by_project: bool,
    narrowed: Option<NarrowedScan>,
    now: OffsetDateTime,
) -> Result<Output> {
    let (all, claims, top_projects_report) = match narrowed {
        Some(narrowed) => {
            crate::entries::warn_unsupported(&mut ctx.warnings, &narrowed.unsupported);
            let claims = ctx.finish_scan_with_claims_at(&narrowed.tasks, now, true)?;
            (narrowed.tasks, claims, Some(narrowed.report))
        }
        None => {
            let (all, claims) = ctx.scan_with_claims_at(now)?;
            (all, claims, None)
        }
    };
    let prefixes = ctx.scope.prefixes();
    let hierarchy = crate::hierarchy::view_of(&all, &prefixes, &ctx.registry);
    let mut wait = crate::park_wait::WaitEvaluator::new();
    wait.seed_scan(&ctx.registry, ctx.scope.projects(), &all);
    let rows = super::parked::rows_with_records(
        &mut ctx, &all, &hierarchy, &claims, now, waiting_on, actions, &mut wait,
    )?;
    wait.emit_metrics_if_enabled("list --parked");
    let warnings = std::mem::take(&mut ctx.warnings);
    check_parent(&filter, &all, |parent| {
        rows.iter().any(|(row, _)| {
            Fields::of_row(row, &ctx.registry)
                .is_some_and(|fields| fields.parent.as_ref() == Some(parent))
        })
    })?;
    filter.resolve_under(&hierarchy, &ctx.registry)?;
    let mut tasks: Vec<ParkedRow> = rows
        .into_iter()
        .filter(|(_, task)| {
            links.is_empty() || task.as_ref().is_some_and(|task| links.matches(task))
        })
        .filter(|(_, task)| match (text, task) {
            // The text matches the copy the row shows; an unresolved park has none.
            (Some(text), Some(task)) => text.matches(task),
            (Some(_), None) => false,
            (None, _) => true,
        })
        .map(|(row, _)| row)
        .filter(|row| match Fields::of_row(row, &ctx.registry) {
            // An unresolved park has no record to match: shown only when nothing filters.
            None => filter.is_empty(),
            // The parked pool is every open status, shelved included, so a surviving
            // shelved park stays visible for cleanup.
            Some(fields) => {
                (!filter.statuses().is_empty() || fields.status.is_open())
                    && filter.matches(&fields)
            }
        })
        .collect();
    // The rows are most recently parked first, so the limit keeps the newest parks.
    if let Some(limit) = limit {
        tasks.truncate(limit);
    }
    let colors = ctx.project_colors();
    let sections = by_project.then(|| {
        project_sections(
            tasks.iter().map(|row| row.id.clone()),
            &ctx.registry,
            &colors,
        )
    });
    let mut out = Output::Parked(ParkedOut {
        top_projects: top_projects_report,
        tasks,
        warnings,
        sections,
    });
    let activity = crate::activity::ActivityIndex::of_scan(&all, &ctx.registry, now);
    out.paint_projects(&colors);
    out.paint_activity(&activity);
    Ok(out)
}

/// `--by-project`: the rows' positions in their listing order, partitioned A-Z by each
/// id's canonical project (a displaced suffix included). An id that does not parse, such
/// as a malformed park key, is kept in a trailing [`ProjectSection::UNRESOLVED`] section.
fn project_sections(
    ids: impl Iterator<Item = String>,
    registry: &Registry,
    colors: &crate::output::ProjectColors,
) -> Vec<ProjectSection> {
    let mut projects: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut unresolved = Vec::new();
    for (index, id) in ids.enumerate() {
        match TaskId::parse(&id) {
            Ok(id) => projects
                .entry(registry.canonical_id(&id).prefix)
                .or_default()
                .push(index),
            Err(_) => unresolved.push(index),
        }
    }
    let mut sections: Vec<ProjectSection> = projects
        .into_iter()
        .map(|(prefix, rows)| ProjectSection {
            color: colors.get(&prefix).copied(),
            heading: prefix,
            rows,
        })
        .collect();
    if !unresolved.is_empty() {
        sections.push(ProjectSection {
            heading: ProjectSection::UNRESOLVED.to_string(),
            color: None,
            rows: unresolved,
        });
    }
    sections
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::FilterArgs;
    use crate::scope::Scope;

    #[test]
    fn filtered_commands_keep_the_full_precision_invocation_clock() {
        use crate::cli::Command;
        use clap::Parser;

        let dir = tempfile::tempdir().unwrap();
        let prefix = format!("z{:07}", std::process::id() % 10_000_000);
        assert!(
            !crate::claims::ClaimStore::path_for(&prefix)
                .unwrap()
                .exists()
        );
        let project = Project::init(dir.path(), &prefix, None).unwrap();
        for (suffix, stamp) in [
            ("000001", "2026-12-08T10:00:00Z"),
            ("000002", "2026-12-08T10:00:01Z"),
            ("000003", "2026-12-08T12:00:00Z"),
        ] {
            let id = format!("{prefix}-{suffix}");
            std::fs::write(
                project.tasks_dir().join(format!("{id}.md")),
                format!("---\nid: {id}\ntitle: Timed work\nstatus: todo\npriority: 2\nprocess: direct\ncomplexity: low\ncreated: {stamp}\nupdated: {stamp}\ndepends: []\ntags: []\n---\n"),
            ).unwrap();
        }
        let context = || {
            let mut registry = Registry::default();
            registry.register(&prefix, &project.root).unwrap();
            ReadCtx {
                host: std::sync::Arc::new(crate::config::HostConfig::default()),
                scope: Scope::Local(Box::new(project.clone())),
                registry,
                warnings: vec![],
                shorthand: crate::shorthand::Shorthand::new(dir.path().to_path_buf()),
            }
        };
        let now = OffsetDateTime::parse(
            "2026-12-08T12:00:00.750Z",
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap();
        for (flag, bound, suffixes) in [
            ("--until", "now", &["000001", "000002", "000003"][..]),
            ("--since", "now", &[]),
            ("--since", "2h", &["000002", "000003"]),
        ] {
            let expected: BTreeSet<_> = suffixes
                .iter()
                .map(|suffix| format!("{prefix}-{suffix}"))
                .collect();
            for name in ["list", "ready", "tree"] {
                let command = crate::cli::Cli::try_parse_from(["tasks", name, flag, bound])
                    .unwrap()
                    .command;
                let output = match command {
                    Command::List { list } => list_at(context(), list, None, false, now),
                    Command::Ready { filter, .. } => super::super::ready::ready_at(
                        context(),
                        filter,
                        None,
                        Some("high".into()),
                        vec![],
                        false,
                        now,
                    ),
                    Command::Tree {
                        priority,
                        time,
                        selection,
                        ..
                    } => {
                        let filter = FilterArgs {
                            time,
                            priority,
                            ..Default::default()
                        };
                        super::super::tree::tree_at(
                            context(),
                            None,
                            false,
                            crate::output::Format::Json,
                            filter,
                            selection,
                            now,
                        )
                    }
                    _ => unreachable!(),
                }
                .unwrap();
                let ids: BTreeSet<_> = match output {
                    Output::List(out) => out.tasks.into_iter().map(|row| row.id).collect(),
                    Output::Tree(out) => {
                        out.nodes.into_iter().map(|node| node.summary.id).collect()
                    }
                    _ => unreachable!(),
                };
                assert_eq!(ids, expected, "{name} {flag} {bound}");
            }
        }
    }

    /// Score evidence is a prefix on the otherwise unchanged row, in every read that ranks.
    #[test]
    fn scored_rows_prefix_the_plain_row_at_a_fixed_clock() {
        use crate::cli::Command;
        use clap::Parser;

        let dir = tempfile::tempdir().unwrap();
        let prefix = format!("y{:07}", std::process::id() % 10_000_000);
        assert!(
            !crate::claims::ClaimStore::path_for(&prefix)
                .unwrap()
                .exists()
        );
        let project = Project::init(dir.path(), &prefix, None).unwrap();
        for (suffix, title, session) in [
            ("000001", "Parser parser", "codex:one"),
            ("000002", "Parser notes", "codex:two"),
        ] {
            let id = format!("{prefix}-{suffix}");
            std::fs::write(
                project.tasks_dir().join(format!("{id}.md")),
                format!("---\nid: {id}\ntitle: {title}\nstatus: todo\npriority: 2\nprocess: direct\ncomplexity: low\ncreated: 2026-12-03T12:00:00Z\nupdated: 2026-12-08T12:00:00Z\ndepends: []\ntags: [cli]\n---\n\n## Notes\n\n- 2026-12-03T12:00:00Z (main): started\n  provenance: {{\"harness_session\":\"{session}\",\"harness_session_source\":\"CODEX_THREAD_ID\"}}\n"),
            )
            .unwrap();
        }
        let now = crate::time::parse("2026-12-08T12:00:00Z").unwrap();
        let read = |args: &[&str], search: Option<Search>| -> Vec<String> {
            let mut registry = Registry::default();
            registry.register(&prefix, &project.root).unwrap();
            let ctx = ReadCtx {
                host: std::sync::Arc::new(crate::config::HostConfig::default()),
                scope: Scope::Local(Box::new(project.clone())),
                registry,
                warnings: vec![],
                shorthand: crate::shorthand::Shorthand::new(dir.path().to_path_buf()),
            };
            let command = crate::cli::Cli::try_parse_from([&["tasks"], args].concat())
                .unwrap()
                .command;
            let output = match command {
                Command::List { list } => list_at(ctx, list, search, false, now),
                Command::Ready { filter, .. } => super::super::ready::ready_at(
                    ctx,
                    filter,
                    None,
                    Some("high".into()),
                    vec![],
                    false,
                    now,
                ),
                Command::Tree { selection, .. } => super::super::tree::tree_at(
                    ctx,
                    None,
                    false,
                    crate::output::Format::Json,
                    FilterArgs::default(),
                    selection,
                    now,
                ),
                _ => unreachable!(),
            }
            .unwrap();
            let raw = |row: serde_json::Result<String>| row.unwrap();
            let mut rows: Vec<String> = match &output {
                Output::List(out) => out
                    .tasks
                    .iter()
                    .map(serde_json::to_string)
                    .map(raw)
                    .collect(),
                Output::Tree(out) => out
                    .nodes
                    .iter()
                    .map(serde_json::to_string)
                    .map(raw)
                    .collect(),
                _ => unreachable!(),
            };
            // Order is checked elsewhere; here each row is compared with its plain form.
            rows.sort_by_key(|row| row.contains("-000002\""));
            rows
        };

        let plain = read(&["list"], None);
        assert_eq!(plain.len(), 2);
        for row in &plain {
            assert!(row.starts_with(&format!("{{\"id\":\"{prefix}-")), "{row}");
            assert!(!row.contains("\"score\":"), "{row}");
        }
        assert_eq!(read(&["ready"], None), plain);
        assert_eq!(read(&["tree", "-n", "2"], None), plain);

        let scored = |evidence: [&str; 2]| -> Vec<String> {
            plain
                .iter()
                .zip(evidence)
                .map(|(row, evidence)| format!("{{{evidence},{}", &row[1..]))
                .collect()
        };
        let focus = scored(
            [r#""score":0.5584962500721156,"sessions":1,"unstamped":0,"unresolved_pieces":0,"visits":0.5,"spread":0.0,"effort":0.5849625007211562"#;
                2],
        );
        assert_eq!(read(&["list", "--sort", "focus"], None), focus);
        assert_eq!(read(&["tree", "--sort", "focus"], None), focus);
        let ranked = scored([
            r#""score":0.36464311358790924,"matched_fields":["title"]"#,
            r#""score":0.25525017951153645,"matched_fields":["title"]"#,
        ]);
        assert_eq!(
            read(&["list"], Some(Search::Ranked("parser".into()))),
            ranked
        );
        for row in focus.iter().chain(&ranked) {
            assert_eq!(row.matches("\"score\":").count(), 1, "{row}");
        }
    }
}
