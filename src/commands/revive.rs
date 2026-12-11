//! `tasks revive`: restore decayed tasks, with the decayed ancestors and prerequisites
//! they need to be workable, to the status each decayed from (docs/task-model.md). The
//! whole set is built and checked before any write; a write that fails stops the call
//! after committing what landed, and the same command run again finishes it.
use super::{Ctx, open_project_write_ctx, parse_id};
use crate::config::HostConfig;
use crate::decay::report::{LeftRow, ReviveReport, RevivedRow};
use crate::decay::restore::{self, Member, Reason};
use crate::decayed::{Standing, events, is_decayed};
use crate::error::{Error, Result};
use crate::model::{Status, Task, TaskId};
use crate::output::Output;
use crate::registry::Registry;
use crate::repo::Project;
use crate::scope::Origin;
use crate::shorthand::Shorthand;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

pub(super) fn run(dir: Option<&Path>, host: Arc<HostConfig>, ids: &[String]) -> Result<Output> {
    let registry = Registry::load()?;
    let start = super::start_dir(dir)?;
    let shorthand = Shorthand::new(start.clone());
    let ids = ids
        .iter()
        .map(|id| parse_id(&registry, &shorthand, id))
        .collect::<Result<Vec<_>>>()?;
    let mut outcome = revive_ids(&registry, &host, &start, &ids)?;
    crate::record_commit::commit_written(&mut outcome.warnings);
    Ok(Output::Revive(ReviveReport {
        revived: outcome
            .revived
            .iter()
            .map(|r| RevivedRow {
                id: r.id.clone(),
                status: r.status,
                reason: r.reason.as_str(),
            })
            .collect(),
        left_decayed: outcome
            .left_decayed
            .iter()
            .map(|(id, parent)| LeftRow {
                id: id.clone(),
                parent: parent.clone(),
            })
            .collect(),
        warnings: outcome.warnings,
    }))
}

pub(crate) struct Revived {
    pub(crate) id: TaskId,
    pub(crate) status: Status,
    pub(crate) reason: Reason,
}

pub(crate) struct Outcome {
    pub(crate) revived: Vec<Revived>,
    /// Each decayed child of a revived task that stays decayed, with that parent.
    pub(crate) left_decayed: Vec<(TaskId, TaskId)>,
    pub(crate) warnings: Vec<String>,
}

/// Builds and checks the restore set of `ids`, then writes it in order, a batch per run
/// of consecutive members of one project under that project's lock. The caller commits
/// a successful run; a failed write commits what landed before it and names both.
/// Shared by the command and by `tasks feedback`.
pub(crate) fn revive_ids(
    registry: &Registry,
    host: &Arc<HostConfig>,
    start: &Path,
    ids: &[TaskId],
) -> Result<Outcome> {
    let mut projects: BTreeMap<String, Project> = BTreeMap::new();
    let set = restore::restore_set(registry, ids, |id| {
        let project = open(registry, &mut projects, &id.prefix)?;
        match project.read_task(id) {
            Ok(task) => Ok(Some(task)),
            Err(Error::TaskNotFound(_)) => Ok(None),
            Err(error) => Err(error),
        }
    })?;
    for member in &set.members {
        let project = open(registry, &mut projects, &member.id.prefix)?;
        super::reject_retired(registry, project)?;
    }
    let mut outcome = Outcome {
        revived: Vec::new(),
        left_decayed: Vec::new(),
        warnings: Vec::new(),
    };
    for id in &set.already_open {
        outcome
            .warnings
            .push(format!("{id} is already open; it was not written"));
    }
    for id in &set.closed_ancestors {
        outcome.warnings.push(format!(
            "{id} is closed and not decayed, so it stays closed over the tasks revived beneath it"
        ));
    }
    for batch in set.members.chunk_by(|a, b| a.id.prefix == b.id.prefix) {
        let written = write_batch(host, start, batch, &mut outcome);
        if let Err((failed, error)) = written {
            crate::record_commit::commit_written(&mut outcome.warnings);
            let before: Vec<String> = outcome.revived.iter().map(|r| r.id.to_string()).collect();
            let before = if before.is_empty() {
                "none".to_string()
            } else {
                before.join(", ")
            };
            // The error carries what the run would have warned, the partial commit's
            // outcome included, since a failed run prints no report.
            let warnings = if outcome.warnings.is_empty() {
                String::new()
            } else {
                format!("; warnings: {}", outcome.warnings.join("; "))
            };
            return Err(error.with_suffix(&format!(
                "; {failed} was not revived; already revived: {before}; run the same command again to finish{warnings}"
            )));
        }
    }
    outcome.left_decayed = left_decayed(registry, &mut projects, &set.members)?;
    Ok(outcome)
}

/// Opens `prefix`'s registered project once per call.
fn open<'a>(
    registry: &Registry,
    projects: &'a mut BTreeMap<String, Project>,
    prefix: &str,
) -> Result<&'a Project> {
    if !projects.contains_key(prefix) {
        let project = crate::scope::open_registered(registry, prefix, Origin::Prefix)?;
        projects.insert(prefix.to_string(), project);
    }
    Ok(&projects[prefix])
}

fn write_batch(
    host: &Arc<HostConfig>,
    start: &Path,
    batch: &[Member],
    outcome: &mut Outcome,
) -> std::result::Result<(), (TaskId, Error)> {
    let prefix = batch[0].id.prefix.clone();
    let mut ctx = open_project_write_ctx(Some(start), Some(prefix), host.clone())
        .map_err(|error| (batch[0].id.clone(), error))?;
    for member in batch {
        write_one(&mut ctx, member).map_err(|error| (member.id.clone(), error))?;
        outcome.revived.push(Revived {
            id: member.id.clone(),
            status: member.to,
            reason: member.reason,
        });
    }
    outcome.warnings.append(&mut ctx.warnings);
    Ok(())
}

/// One revival under the batch's lock: the stale-copy load, the check that the record
/// still stands decayed on the same single receipt, the transformation and the save.
fn write_one(ctx: &mut Ctx, member: &Member) -> Result<()> {
    let mut task = super::load(ctx, &member.id.to_string())?;
    let unchanged = is_decayed(&task)
        && matches!(events(&task).standing, Standing::One { note, .. }
            if (note.at.as_str(), note.text.as_str()) == (member.receipt.0.as_str(), member.receipt.1.as_str()));
    if !unchanged {
        return Err(Error::Validation(format!(
            "{} changed since its restore set was checked; it is no longer decayed on the same receipt",
            member.id
        )));
    }
    let owner = super::mutate::owner_name(&ctx.project)?;
    let stamp = super::mutate::occurrence_stamp(&mut ctx.warnings);
    let now = crate::time::now();
    restore::mark_revived(
        &ctx.registry,
        &mut task,
        member.to,
        &owner,
        stamp.provenance,
        &now,
    )?;
    super::mutate::save(ctx, &mut task)
}

/// Each decayed child of a revived member that is not itself in the set, with its parent.
fn left_decayed(
    registry: &Registry,
    projects: &mut BTreeMap<String, Project>,
    members: &[Member],
) -> Result<Vec<(TaskId, TaskId)>> {
    let restored: BTreeSet<&TaskId> = members.iter().map(|m| &m.id).collect();
    let mut scans: BTreeMap<String, Vec<Task>> = BTreeMap::new();
    let mut out = Vec::new();
    for member in members {
        let prefix = &member.id.prefix;
        if !scans.contains_key(prefix) {
            let tasks = open(registry, projects, prefix)?.scan()?;
            scans.insert(prefix.clone(), tasks);
        }
        for child in &scans[prefix] {
            let child_id = registry.canonical_id(&child.id);
            let parent = child.parent.as_ref().map(|p| registry.canonical_id(p));
            if parent.as_ref() == Some(&member.id)
                && is_decayed(child)
                && !restored.contains(&child_id)
            {
                out.push((child_id, member.id.clone()));
            }
        }
    }
    out.sort();
    Ok(out)
}
