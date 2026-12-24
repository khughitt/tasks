//! `tasks ready` command handler.

use super::ReadCtx;
use super::select::{
    halt_rows, halt_snapshots, ready_tasks, retain_allowed, retain_unheld, review_deps,
    vocabularies, warn_hidden, warn_paused,
};
use crate::cli::FilterArgs;
use crate::error::Result;
use crate::filter::{TaskFilter, check_parent};
use crate::needs::Without;
use crate::output::{DateColumn, ListOut, Output, TaskSummary};
use crate::query::deferred_omission;
use crate::when::TimeMode;
use std::collections::BTreeMap;
use time::OffsetDateTime;

pub(super) fn ready(
    ctx: ReadCtx,
    filter: FilterArgs,
    limit: Option<usize>,
    max_complexity: Option<String>,
    without: Vec<String>,
    paint_tags: bool,
) -> Result<Output> {
    ready_at(
        ctx,
        filter,
        limit,
        max_complexity,
        without,
        paint_tags,
        OffsetDateTime::now_utc(),
    )
}

pub(super) fn ready_at(
    mut ctx: ReadCtx,
    filter: FilterArgs,
    limit: Option<usize>,
    max_complexity: Option<String>,
    without: Vec<String>,
    paint_tags: bool,
    now: OffsetDateTime,
) -> Result<Output> {
    let cutoff = crate::complexity::cutoff(max_complexity.as_deref())?;
    let without = Without::from_env(&without, &vocabularies(&ctx.scope))?;
    let mut filter = TaskFilter::parse(&filter, &[], &ctx.registry, &ctx.shorthand, now)?;
    filter.validate_time_mode(TimeMode::Ready)?;
    let (all, claims) = ctx.scan_with_claims_at(now)?;
    let prefixes = ctx.scope.prefixes();
    let hierarchy = crate::hierarchy::view_of(&all, &prefixes, &ctx.registry);
    check_parent(&filter, &all, |_| false)?;
    filter.resolve_under(&hierarchy, &ctx.registry)?;
    let deps = review_deps(&mut ctx, &all)?;
    let snapshots = halt_snapshots(&mut ctx, &all);
    let mut picked = ready_tasks(
        &mut ctx, &all, &hierarchy, &deps, &claims, &snapshots, &filter, now, None,
    )?;
    let halts = halt_rows(&snapshots, &all);
    let hidden = retain_allowed(&mut picked.tasks, &snapshots);
    warn_hidden(&mut ctx, hidden);
    if !without.is_empty() {
        let vocabs = vocabularies(&ctx.scope);
        let hidden = without.retain(&mut picked.tasks, &vocabs);
        let _ = without.retain(&mut picked.deferred, &vocabs);
        ctx.warnings.extend(without.warning(hidden));
    }
    if let Some(cutoff) = cutoff {
        let hidden = crate::complexity::apply(&mut picked.tasks, cutoff, &claims);
        ctx.warnings
            .extend(crate::complexity::warnings(cutoff, &hidden));
        let _ = crate::complexity::apply(&mut picked.deferred, cutoff, &claims);
    }
    retain_unheld(&mut ctx, &mut picked.tasks, now)?;
    if let Some(warning) = deferred_omission(&picked.deferred) {
        ctx.warnings.push(warning);
    }
    warn_paused(
        &mut ctx,
        &hierarchy,
        picked.paused,
        &snapshots,
        &without,
        cutoff,
        &claims,
    );
    let mut tasks = picked.tasks;
    if let Some(limit) = limit {
        tasks.truncate(limit);
    }
    let colors = ctx.project_colors();
    let mut out = Output::List(ListOut {
        top_projects: None,
        focus: None,
        sample: None,
        tasks: tasks
            .iter()
            .map(|task| TaskSummary::of(task, &hierarchy, &deps, Some(&claims), &ctx.registry, now))
            .collect(),
        halts,
        warnings: ctx.warnings,
        date: DateColumn::Updated,
        sections: None,
    });
    let activity = crate::activity::ActivityIndex::of_scan(&all, &ctx.registry, now);
    out.paint_projects(&colors);
    out.paint_activity(&activity);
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
