//! `tasks next` command handler.

use super::ReadCtx;
use super::select::{
    halt_rows, halt_snapshots, ready_tasks, retain_allowed, retain_unheld, review_deps,
    vocabularies, warn_hidden, warn_paused,
};
use crate::cli::FilterArgs;
use crate::error::Result;
use crate::filter::TaskFilter;
use crate::needs::Without;
use crate::output::{NextOut, Output};
use crate::query::deferred_omission;
use time::OffsetDateTime;

/// The head of `ready` in the show shape, so a caller can start on it without a second
/// lookup. Nothing ready is a normal state: null, warnings, exit 0.
pub(super) fn next(
    mut ctx: ReadCtx,
    max_complexity: Option<String>,
    without: Vec<String>,
    under: Option<String>,
    fetch: crate::resolve::Fetch,
) -> Result<Output> {
    let cutoff = crate::complexity::cutoff(max_complexity.as_deref())?;
    let without = Without::from_env(&without, &vocabularies(&ctx.scope))?;
    let now = OffsetDateTime::now_utc();
    let mut filter = TaskFilter::parse(
        &FilterArgs {
            under,
            ..FilterArgs::default()
        },
        &[],
        &ctx.registry,
        &ctx.shorthand,
        now,
    )?;
    let (all, claims) = ctx.scan_with_claims_at(now)?;
    let prefixes = ctx.scope.prefixes();
    let hierarchy = crate::hierarchy::view_of(&all, &prefixes, &ctx.registry);
    filter.resolve_under(&hierarchy, &ctx.registry)?;
    let deps = review_deps(&mut ctx, &all)?;
    let mut wait = crate::park_wait::WaitEvaluator::new();
    wait.seed_scan(&ctx.registry, ctx.scope.projects(), &all);
    let _ = super::parked::rows(&mut ctx, &all, &hierarchy, &claims, now, &mut wait)?;
    let candidates = super::parked::candidates(
        &mut ctx,
        &all,
        &hierarchy,
        &deps,
        &claims,
        &filter,
        now,
        Some(&mut wait),
    )?;
    let snapshots = halt_snapshots(&mut ctx, &all);
    let ready = ready_tasks(
        &mut ctx,
        &all,
        &hierarchy,
        &deps,
        &claims,
        &snapshots,
        &filter,
        now,
        Some(&mut wait),
    )?;
    // One pool in pick order — parked candidates first, then the ready list — with each
    // task once, so a parked todo that is also ready is hidden and counted once.
    let mut pool = candidates.tasks;
    for task in ready.tasks {
        if !pool.iter().any(|candidate| candidate.id == task.id) {
            pool.push(task);
        }
    }
    let halts = halt_rows(&snapshots, &all);
    let hidden = retain_allowed(&mut pool, &snapshots);
    warn_hidden(&mut ctx, hidden);
    let mut omitted = candidates.deferred;
    for task in ready.deferred {
        if !omitted.iter().any(|held| held.id == task.id) {
            omitted.push(task);
        }
    }
    if !without.is_empty() {
        let vocabs = vocabularies(&ctx.scope);
        let hidden = without.retain(&mut pool, &vocabs);
        let _ = without.retain(&mut omitted, &vocabs);
        ctx.warnings.extend(without.warning(hidden));
    }
    if let Some(cutoff) = cutoff {
        let hidden = crate::complexity::apply(&mut pool, cutoff, &claims);
        ctx.warnings
            .extend(crate::complexity::warnings(cutoff, &hidden));
        let _ = crate::complexity::apply(&mut omitted, cutoff, &claims);
    }
    // On the whole pool, so parked-agent candidates pass the same gate.
    retain_unheld(&mut ctx, &mut pool, now)?;
    if let Some(warning) = deferred_omission(&omitted) {
        ctx.warnings.push(warning);
    }
    // A parked todo is both a candidate and a ready row; `warn_paused` counts ids in a
    // set, so it is counted once.
    let mut paused = candidates.paused;
    paused.extend(ready.paused);
    warn_paused(
        &mut ctx, &hierarchy, paused, &snapshots, &without, cutoff, &claims,
    );
    let next = match pool.into_iter().next() {
        None => None,
        Some(task) => {
            let project = ctx
                .scope
                .projects()
                .iter()
                .find(|project| project.prefix == task.id.prefix)
                .expect("a ready task was scanned from a project in scope");
            let mut warnings = Vec::new();
            let fields = super::show::describe(
                project,
                &ctx.registry,
                &task.id,
                &all,
                Some(&claims),
                &mut warnings,
                now,
                fetch,
                &ctx.host,
            )?;
            ctx.warnings.extend(warnings);
            Some(fields)
        }
    };
    Ok(Output::Next(Box::new(NextOut {
        next,
        halts,
        warnings: ctx.warnings,
    })))
}
