//! `tasks decay`: the tasks past their lifetime with no attention, what an exemption or a
//! hold keeps, and the weekly trend (docs/task-model.md). Without `--apply` it writes
//! nothing: no record, no claim-store repair, no commit. With it, each task is decided
//! again under its project's lock and written in `write_order`; the run then commits
//! what it wrote and reports, whatever it had to skip.
use super::{Ctx, ReadCtx, open_project_write_ctx};
use crate::config::HostConfig;
use crate::decay::lifetimes::Lifetimes;
use crate::decay::report::{Applied, Skip};
use crate::decay::select::{Decision, Due, Selection, Snapshot};
use crate::decay::{order, report, select, write};
use crate::error::{Error, Result};
use crate::model::{Status, TaskId};
use crate::output::Output;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

pub(super) fn run(
    ctx: ReadCtx,
    dir: Option<&Path>,
    lifetime: &[String],
    apply: bool,
) -> Result<Output> {
    let lifetimes = Lifetimes::from_host(&ctx.host).with_overrides(lifetime)?;
    let now = crate::time::parse(&crate::time::now())?;
    let cwd = super::start_dir(dir)?;
    let mut snapshot = select::Snapshot::capture(&ctx.registry, &cwd, now)?;
    let scope = ctx.scope.prefixes();
    let selection = select::select(&snapshot, &scope, &lifetimes);
    if !apply {
        return Ok(Output::Decay(report::dry_run(
            &snapshot,
            &scope,
            lifetimes,
            selection,
            ctx.warnings,
        )));
    }
    let unreachable = snapshot.unreachable();
    if !unreachable.is_empty() {
        return Err(Error::Validation(format!(
            "decay --apply writes nothing while a registered project is unreachable, since its tasks could hold any of these: {}",
            unreachable.join(", ")
        )));
    }
    crate::retained::test_observer::event("decay_scanned", "")?;
    let applied = apply_selection(&ctx.host, dir, &mut snapshot, &selection, &lifetimes);
    Ok(Output::Decay(report::applied(
        &snapshot,
        &scope,
        lifetimes,
        selection,
        applied,
        ctx.warnings,
    )))
}

/// Writes the selection in `write_order`, a batch per run of consecutive tasks of one
/// project, each task decided again under that project's lock; then commits. Once
/// writing starts every failure is a skip or a warning.
fn apply_selection(
    host: &Arc<HostConfig>,
    dir: Option<&Path>,
    snapshot: &mut Snapshot,
    selection: &Selection,
    lifetimes: &Lifetimes,
) -> Applied {
    let set: BTreeSet<TaskId> = selection.set.keys().cloned().collect();
    let order = order::write_order(&set, snapshot);
    let mut applied = Applied {
        written: Vec::new(),
        skipped: Vec::new(),
        warnings: Vec::new(),
    };
    // The tasks written in this run and those still to come that were not skipped.
    let mut remaining = set;
    for batch in order.chunk_by(|a, b| a.prefix == b.prefix) {
        let mut ctx = match start_batch(host, dir, snapshot, batch) {
            Ok(ctx) => ctx,
            Err(error) => {
                for id in batch {
                    remaining.remove(id);
                    applied
                        .skipped
                        .push((id.clone(), Skip::Refused, error.to_string()));
                }
                continue;
            }
        };
        for id in batch {
            let skipped: Vec<&TaskId> = applied.skipped.iter().map(|(id, _, _)| id).collect();
            if let Some(member) = snapshot
                .members(id)
                .into_iter()
                .find(|member| skipped.contains(&member))
            {
                remaining.remove(id);
                applied.skipped.push((
                    id.clone(),
                    Skip::MemberSkipped,
                    format!("member {member} was skipped"),
                ));
                continue;
            }
            let due = match snapshot.decide(id, lifetimes, &remaining) {
                Decision::Decay(due) => due,
                other => {
                    remaining.remove(id);
                    applied
                        .skipped
                        .push((id.clone(), Skip::Changed, other.describe()));
                    continue;
                }
            };
            match write_one(&mut ctx, id, &due) {
                Ok((before, task)) => {
                    snapshot.record_written(task);
                    applied.written.push((id.clone(), before, due));
                }
                Err(error) => {
                    remaining.remove(id);
                    applied
                        .skipped
                        .push((id.clone(), Skip::Refused, error.to_string()));
                }
            }
        }
        applied.warnings.append(&mut ctx.warnings);
    }
    let order: Vec<String> = applied
        .written
        .iter()
        .map(|(id, _, _)| id.to_string())
        .collect();
    crate::record_commit::commit_decay(&mut applied.warnings, &order);
    applied
}

/// Takes the batch's project lock, then reads that project and the batch's neighbours
/// in other projects again.
fn start_batch(
    host: &Arc<HostConfig>,
    dir: Option<&Path>,
    snapshot: &mut Snapshot,
    batch: &[TaskId],
) -> Result<Ctx> {
    let prefix = batch[0].prefix.clone();
    let ctx = open_project_write_ctx(dir, Some(prefix.clone()), host.clone())?;
    snapshot.refresh_project(&ctx.project)?;
    let neighbours: BTreeSet<TaskId> = batch
        .iter()
        .flat_map(|id| snapshot.foreign_neighbours(id))
        .collect();
    snapshot.refresh_tasks(&neighbours)?;
    Ok(ctx)
}

/// One decay under the batch's lock: the stale-copy load, the claim guard for a drop,
/// the open-descendant refusal, the record transformation and the save. Returns the
/// status before and the record written.
fn write_one(ctx: &mut Ctx, id: &TaskId, due: &Due) -> Result<(Status, crate::model::Task)> {
    let mut task = super::load(ctx, &id.to_string())?;
    let before = task.status;
    ctx.claim_guard(&task.id, Status::Dropped, false)?;
    let all = ctx.project.scan()?;
    let open: Vec<String> = crate::hierarchy::open_descendants(&all, &task.id, &ctx.registry)
        .iter()
        .map(|task| task.id.to_string())
        .collect();
    if !open.is_empty() {
        return Err(Error::OpenDescendants(task.id.to_string(), open.join(", ")));
    }
    let owner = super::mutate::owner_name(&ctx.project)?;
    let stamp = super::mutate::occurrence_stamp(&mut ctx.warnings);
    let now = crate::time::now();
    write::mark_decayed(
        &ctx.registry,
        &mut task,
        due,
        &owner,
        stamp.provenance,
        &now,
    )?;
    super::mutate::save(ctx, &mut task)?;
    Ok((before, task))
}
