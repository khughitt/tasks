//! `tasks lanes`, and the `lanes` rows `prime` shares with it (docs/user-guide.md). The
//! builder is `crate::lanes`; this module gathers what it reads.

use super::ReadCtx;
use crate::claims::ClaimSnapshot;
use crate::cli::WithoutArgs;
use crate::error::Result;
use crate::halt::HaltSnapshot;
use crate::holds::{HoldSnapshot, Mine};
use crate::lanes::{Inputs, LaneRow};
use crate::model::{Complexity, Task, TaskId};
use crate::needs::Without;
use crate::output::{LanesOut, Output};
use std::collections::{HashMap, HashSet};
use time::OffsetDateTime;

pub fn run(
    mut ctx: ReadCtx,
    without: WithoutArgs,
    max_complexity: Option<String>,
) -> Result<Output> {
    let cutoff = crate::complexity::cutoff(max_complexity.as_deref())?;
    // The strict-flag, lenient-variable union `ready`, `next`, and `prime` build.
    let without = Without::from_env(&without.without, &super::select::vocabularies(&ctx.scope))?;
    let (all, claims) = ctx.scan_with_claims()?;
    let now = crate::time::parse(&crate::time::now())?;
    let prefixes = ctx.scope.prefixes();
    let hierarchy = crate::hierarchy::view_of(&all, &prefixes, &ctx.registry);
    let halts = super::select::halt_snapshots(&mut ctx, &all);
    let deps = super::select::review_deps(&mut ctx, &all)?;
    let lanes = rows(
        &mut ctx, &all, &hierarchy, &deps, &claims, &halts, cutoff, &without, now, None,
    )?;
    let colors = ctx.project_colors();
    let mut out = Output::Lanes(LanesOut {
        lanes,
        warnings: ctx.warnings,
    });
    let activity = crate::activity::ActivityIndex::of_scan(&all, &ctx.registry, now);
    out.paint_projects(&colors);
    out.paint_activity(&activity);
    Ok(out)
}

/// Every open, unshelved lane in scope as a `LaneRow`. Dependencies are resolved only for
/// `dependency_readers`, as `ready_tasks` resolves only its candidates' (docs/user-guide.md
/// step 1), so a dependency that only closed, shelved, or paused work names can never
/// fail the view or `prime`. Holds are read as `ready` reads them. `deps` is
/// `all`'s dependency view (docs/user-guide.md).
#[allow(clippy::too_many_arguments)]
pub(super) fn rows<'a>(
    ctx: &mut ReadCtx,
    all: &'a [Task],
    hierarchy: &'a crate::hierarchy::HierarchyView<'a>,
    deps: &crate::review::Deps,
    claims: &ClaimSnapshot,
    halts: &HashMap<String, HaltSnapshot>,
    cutoff: Option<Complexity>,
    without: &Without,
    now: OffsetDateTime,
    mut wait: Option<&mut crate::park_wait::WaitEvaluator>,
) -> Result<Vec<LaneRow>> {
    if !all
        .iter()
        .any(|task| task.lane && crate::hierarchy::is_active(task))
    {
        return Ok(Vec::new());
    }
    let mut local_wait: Option<crate::park_wait::WaitEvaluator> = None;
    let mut closed: HashMap<TaskId, Option<bool>> = HashMap::new();
    let mut held_watches: HashSet<TaskId> = HashSet::new();
    for task in crate::lanes::dependency_readers(all, hierarchy, claims, &ctx.registry, now) {
        for dependency in &task.depends {
            if closed.contains_key(dependency) {
                continue;
            }
            closed.insert(
                dependency.clone(),
                super::select::known_closed(ctx, all, dependency)?,
            );
        }
        if let Some(park) = claims.park(&task.id)
            && park.waiting_on == crate::claims::WaitingOn::Agent
            && park.awaited_decision.is_some()
        {
            let eval: &mut crate::park_wait::WaitEvaluator = match wait.as_deref_mut() {
                Some(eval) => eval,
                None => local_wait.get_or_insert_with(|| {
                    let mut w = crate::park_wait::WaitEvaluator::new();
                    w.seed_scan(&ctx.registry, ctx.scope.projects(), all);
                    w
                }),
            };
            let authority = crate::park_wait::WaitEvaluator::authority_for(
                &ctx.registry,
                ctx.scope.projects(),
                &task.id.prefix,
            );
            if let Some(wd) = eval.decision_watch_holds(&ctx.registry, &authority, park) {
                if wd.state == crate::park_wait::ItemWaitState::Unknown {
                    let warning = crate::park_wait::decision_watch_unknown_warning(&task.id, &wd);
                    if !ctx.warnings.contains(&warning) {
                        ctx.warnings.push(warning);
                    }
                }
                held_watches.insert(task.id.clone());
            }
        }
    }
    let (holds, mine) = load_holds(ctx, now)?;
    let vocabularies = super::select::vocabularies(&ctx.scope);
    let dependency = |id: &TaskId| closed.get(id).copied().flatten();
    let decision_watch_held = |id: &TaskId| held_watches.contains(id);
    Ok(crate::lanes::build(&Inputs {
        all,
        hierarchy,
        claims,
        registry: &ctx.registry,
        deps,
        dependency: &dependency,
        decision_watch_held: &decision_watch_held,
        halts,
        cutoff,
        without,
        holds: &holds,
        vocabularies: &vocabularies,
        mine: &mine,
        now,
    }))
}

/// The hold gate's inputs, read as `retain_unheld` reads them: a scope whose projects
/// declare no exclusive need reads no claim store and resolves no identity, and an empty
/// snapshot needs no identity. A warning another section of the same command already gave
/// (`prime` also runs `retain_unheld`) is not repeated.
fn load_holds(ctx: &mut ReadCtx, now: OffsetDateTime) -> Result<(HoldSnapshot, Mine)> {
    let exclusive = ctx
        .scope
        .projects()
        .iter()
        .any(|project| project.needs.values().any(|need| need.exclusive));
    if !exclusive {
        return Ok((HoldSnapshot::default(), Mine::default()));
    }
    let (holds, mut fresh) = HoldSnapshot::load(&ctx.registry, now);
    let mine = if holds.is_empty() {
        Mine::default()
    } else {
        super::select::view_holds(&holds, &mut fresh, &ctx.host)?
    };
    for warning in fresh {
        if !ctx.warnings.contains(&warning) {
            ctx.warnings.push(warning);
        }
    }
    Ok((holds, mine))
}
